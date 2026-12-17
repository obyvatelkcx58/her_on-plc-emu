//# programs of a configuration, with what their inputs take and their outputs go to
VAR_GLOBAL
    level, shown : INT := 4;
END_VAR
PROGRAM Show
VAR_INPUT
    n : INT;
END_VAR
VAR_OUTPUT
    twice : INT;
END_VAR
    twice := 2 * n;
END_PROGRAM
CONFIGURATION Plant
    RESOURCE Cpu ON Soft
        TASK Cyclic(INTERVAL := T#20ms, PRIORITY := 1);
        PROGRAM first WITH Cyclic : Show(n := level, twice => shown);
        PROGRAM second : Show(n := 50);
//!     PROGRAM third WITH Nothing : Show; -> there is no task NOTHING
//!     PROGRAM third : Nothing; -> there is no program NOTHING
//!     PROGRAM first : Show; -> the program first is declared twice
//!     TASK Cyclic(INTERVAL := T#1s, PRIORITY := 2); -> TASK Cyclic is declared twice
//!     PROGRAM third : Show(n := nothing); -> NOTHING is not declared
    END_RESOURCE
//! RESOURCE Cpu ON Soft PROGRAM fourth : Show; END_RESOURCE -> RESOURCE Cpu is declared twice
END_CONFIGURATION
//= shown = 8
//= second.twice = 100

//# a configuration without a resource
PROGRAM Count
VAR
    n : INT;
END_VAR
    n := n + 1;
END_PROGRAM
CONFIGURATION Small
    TASK Cyclic(INTERVAL := T#20ms, PRIORITY := 1);
    PROGRAM one WITH Cyclic : Count;
    PROGRAM RETAIN two : Count;
END_CONFIGURATION
//> 2
//= one.n = 2
//= two.n = 2

//# function blocks that a task of their own runs
VAR_GLOBAL
    event : BOOL;
END_VAR
FUNCTION_BLOCK Tally
VAR_INPUT
    step : INT := 1;
END_VAR
VAR_OUTPUT
    n : INT;
END_VAR
    n := n + step;
END_FUNCTION_BLOCK
PROGRAM Main
VAR
    quick, on_event, own : Tally;
END_VAR
    own();
    on_event(step := 5);
END_PROGRAM
CONFIGURATION Plant
    RESOURCE Cpu ON Soft
        TASK Slow(INTERVAL := T#1s, PRIORITY := 5);
        TASK Fast(INTERVAL := T#10ms, PRIORITY := 1);
        TASK Single(SINGLE := event, PRIORITY := 0);
        PROGRAM main WITH Slow : Main(quick WITH Fast, on_event WITH Single);
//!     PROGRAM other : Main(nothing WITH Fast); -> NOTHING is not declared
//!     PROGRAM other : Main(quick WITH Nothing); -> there is no task NOTHING
    END_RESOURCE
END_CONFIGURATION
//= main.quick.n = 1
//= main.own.n = 1
//= main.on_event.step = 5

//# each resource has its global variables, its tasks and its programs
PROGRAM Count
VAR_EXTERNAL
    step, all : INT;
END_VAR
VAR
    n : INT;
END_VAR
    n := n + step;
    all := all + 1;
END_PROGRAM
PROGRAM Alone
VAR_EXTERNAL
    only : INT;
END_VAR
    only := only + 1;
END_PROGRAM
CONFIGURATION Plant
    VAR_GLOBAL
        all : INT;
    END_VAR
    RESOURCE Left ON Soft
        VAR_GLOBAL
            step : INT := 1;
            only : INT := 7;
        END_VAR
        VAR_EXTERNAL
            all : INT;
//!         nothing : INT; -> VAR_EXTERNAL nothing: there is no such global variable
        END_VAR
        TASK Cyclic(INTERVAL := T#10ms, PRIORITY := 1);
        TASK Left1(INTERVAL := T#10ms, PRIORITY := 1);
        PROGRAM main WITH Cyclic : Count;
        PROGRAM alone : Alone;
    END_RESOURCE
    RESOURCE Right ON Soft
        VAR_GLOBAL
            step : INT := 10;
//!         step : REAL; -> step is declared twice
//!         all : INT; -> all is declared twice
        END_VAR
        TASK Cyclic(INTERVAL := T#50ms, PRIORITY := 1);
        PROGRAM main WITH Cyclic : Count;
//!     PROGRAM alone : Alone; -> only of Left is for the programs of that resource: Right.alone runs in Right
//!     PROGRAM second WITH Left1 : Count; -> there is no task LEFT1
    END_RESOURCE
END_CONFIGURATION
//> 2
//= Left.main.n = 2
//= Right.main.n = 20
//= Right.step = 10
//= only = 9
//= all = 4

//# the global variables of two resources, reached in every way
TYPE
    Pump : STRUCT speed : INT; hours : ARRAY[1..2] OF INT; END_STRUCT;
END_TYPE
FUNCTION Faster : INT
VAR_EXTERNAL CONSTANT
    gain : INT;
END_VAR
    Faster := gain;
END_FUNCTION
FUNCTION_BLOCK Raise
VAR_EXTERNAL
    pump1 : Pump;
END_VAR
VAR_IN_OUT
    count : INT;
END_VAR
    pump1.speed := pump1.speed + Faster();
    count := count + 1;
END_FUNCTION_BLOCK
PROGRAM Main
VAR_EXTERNAL
    pump1 : Pump;
    lamp : BOOL;
END_VAR
VAR
    r : Raise;
    far : REF_TO INT := REF(pump1.speed);
    seen : INT;
END_VAR
    r(count := pump1.hours[2]);
    seen := far^;
    lamp := TRUE;
END_PROGRAM
CONFIGURATION Plant
    RESOURCE A ON Soft
        VAR_GLOBAL CONSTANT gain : INT := 2; END_VAR
        VAR_GLOBAL pump1 : Pump := (speed := 100); lamp AT %QX0.1 : BOOL; END_VAR
        PROGRAM one : Main;
    END_RESOURCE
    RESOURCE B ON Soft
        VAR_GLOBAL CONSTANT gain : INT := 5; END_VAR
        VAR_GLOBAL pump1 : Pump := (speed := 200); lamp AT %QX0.2 : BOOL; END_VAR
        PROGRAM two : Main;
    END_RESOURCE
END_CONFIGURATION
//> 2
//= one.seen = 104
//= two.seen = 210
//= A.pump1.hours[2] = 2
//= B.pump1.speed = 210
//= %QX0.1 = TRUE
//= %QX0.2 = TRUE

//# names and settings for the variables of program instances
TYPE
    Card : STRUCT
        in1 AT %I* : BOOL;
        out1 AT %Q* : INT := 7;
    END_STRUCT;
END_TYPE
FUNCTION_BLOCK Drive
VAR
    card1 : Card;
    relay AT %Q* : BOOL;
    gain : INT := 1;
END_VAR
VAR_OUTPUT
    n : INT;
END_VAR
    n := n + gain;
    relay := NOT card1.in1;
    card1.out1 := card1.out1 + gain;
END_FUNCTION_BLOCK
PROGRAM Main
VAR
    d : Drive;
END_VAR
    d();
END_PROGRAM
CONFIGURATION Plant
    RESOURCE Left ON Soft
        PROGRAM main : Main;
    END_RESOURCE
    RESOURCE Right ON Soft
        PROGRAM main : Main;
    END_RESOURCE
    VAR_ACCESS
        first : Left.main.d.n : INT READ_ONLY;
        second : Plant.Right.main.d.n : INT READ_WRITE;
        relay2 : Right.%QX0.2 : BOOL;
//!     third : main.d.n : INT; -> MAIN is not the same in Left and in Right: say which, as Left.MAIN
//!     third : Left.main.d.n : REAL; -> third: the variable is INT, not REAL
//!     third : Left.nothing.n : INT; -> NOTHING is not declared
    END_VAR
    VAR_CONFIG
        Left.main.d.relay AT %QX0.1 : BOOL;
        Right.main.d.relay AT %QX0.2 : BOOL;
        Left.main.d.card1.in1 AT %IX1.0 : BOOL;
        Right.main.d.card1.in1 AT %IX1.1 : BOOL;
        Left.main.d.card1.out1 AT %QW1 : INT;
        Right.main.d.card1.out1 AT %QW2 : INT := 70;
        Right.main.d.gain : INT := 10;
//!     Right.main.d.gain : BOOL := TRUE; -> the variable is INT, not BOOL
//!     Left.main.d.gain AT %QW3 : INT; -> AT in VAR_CONFIG gives an address to a variable declared AT %I*, %Q* or %M*
    END_VAR
END_CONFIGURATION
//= first = 1
//= second = 10
//= %QX0.1 = TRUE
//= %QW1 = 8
//= %QW2 = 80

//# a variable that is left without an address
PROGRAM Main
VAR
    n : INT;
//! relay AT %Q* : BOOL; -> main1.relay is declared AT %Q*: VAR_CONFIG gives it no address
END_VAR
    n := 1;
END_PROGRAM
CONFIGURATION Plant
    RESOURCE Cpu ON Soft
        PROGRAM main1 : Main;
    END_RESOURCE
END_CONFIGURATION
//= main1.n = 1
