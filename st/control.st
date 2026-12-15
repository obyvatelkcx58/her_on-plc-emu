(* control.st: function blocks for the programs that control a process: a pump station, a line,
   a furnace.

   RampLimiter        a value that moves towards its target at most so fast
   FirstOrderLag      a value that follows its input with a time constant
   Integrator         what a value a second adds up to: the energy of a power, the level of a flow
   PiecewiseCurve     y of x on a curve of up to 8 points: a valve, a pump, a sensor
   Hysteresis         a switch that goes on at one value and off at another
   BandTrip           a trip when a value stays outside its band for a time
   Pid                a controller that brings a measured value to its setpoint
   HeartbeatCounter   a counter that goes up once a period, 1 to a top and round again
   HeartbeatWatchdog  whether a master's counter has stopped changing
   StartStopSequencer start, stop and trip of a process: OFF, STARTING, RUNNING, STOPPING, TRIPPED

   Time comes from the timers, from EMU_DT(), the seconds since the program's previous scan, and
   from EMU_TIME(), the time since the start: on a controller, put its own cycle time and its own
   clock there. *)

TYPE
    SequenceState : (SEQ_OFF := 0, SEQ_STARTING := 1, SEQ_RUNNING := 2, SEQ_STOPPING := 3, SEQ_TRIPPED := 4);
END_TYPE

FUNCTION_BLOCK RampLimiter
VAR_INPUT
    IN : LREAL;             (* the target *)
    RATE_UP : LREAL;        (* units a second while OUT rises; 0 or less: no limit *)
    RATE_DOWN : LREAL;      (* units a second while OUT falls; 0 or less: no limit *)
    RESET : BOOL;           (* OUT takes IN at once *)
END_VAR
VAR_OUTPUT
    OUT : LREAL;
    BUSY : BOOL;            (* OUT has not reached IN *)
END_VAR
VAR
    dt : LREAL;
END_VAR
dt := EMU_DT();
IF RESET THEN
    OUT := IN;
ELSIF IN > OUT THEN
    IF RATE_UP > 0.0 THEN
        OUT := MIN(IN, OUT + RATE_UP * dt);
    ELSE
        OUT := IN;
    END_IF;
ELSIF IN < OUT THEN
    IF RATE_DOWN > 0.0 THEN
        OUT := MAX(IN, OUT - RATE_DOWN * dt);
    ELSE
        OUT := IN;
    END_IF;
END_IF;
BUSY := OUT <> IN;
END_FUNCTION_BLOCK

FUNCTION_BLOCK FirstOrderLag
VAR_INPUT
    IN : LREAL;
    TAU : LREAL;            (* the time constant, s; 0 or less: OUT is IN *)
END_VAR
VAR_OUTPUT
    OUT : LREAL;
END_VAR
VAR
    dt : LREAL;
END_VAR
dt := EMU_DT();
IF TAU <= 0.0 THEN
    OUT := IN;
ELSE
    OUT := OUT + (IN - OUT) * MIN(1.0, dt / TAU);
END_IF;
END_FUNCTION_BLOCK

FUNCTION_BLOCK Integrator
VAR_INPUT
    IN : LREAL;             (* units a second: in a second OUT goes up by IN * GAIN *)
    GAIN : LREAL := 1.0;    (* 1.0 / 3600.0 for a value an hour: kW to kWh *)
    LOW : LREAL;            (* OUT stays from LOW to HIGH, when HIGH is above LOW *)
    HIGH : LREAL;
    RESET : BOOL;           (* OUT takes INITIAL, as it does at the first scan *)
    INITIAL : LREAL;
END_VAR
VAR_OUTPUT
    OUT : LREAL;
END_VAR
VAR
    started : BOOL;
END_VAR
IF RESET OR NOT started THEN
    started := TRUE;
    OUT := INITIAL;
ELSE
    OUT := OUT + IN * GAIN * EMU_DT();
END_IF;
IF HIGH > LOW THEN
    OUT := LIMIT(LOW, OUT, HIGH);
END_IF;
END_FUNCTION_BLOCK

FUNCTION PiecewiseCurve : LREAL
VAR_INPUT
    X : LREAL;
    XS : ARRAY[1..8] OF LREAL;      (* the points' x, rising *)
    YS : ARRAY[1..8] OF LREAL;      (* their y *)
    N : INT;                        (* how many points are used, 2 to 8 *)
END_VAR
VAR
    i : INT;
    last : INT;
END_VAR
last := LIMIT(2, N, 8);
IF X <= XS[1] THEN
    PiecewiseCurve := YS[1];
    RETURN;
END_IF;
FOR i := 2 TO last DO
    IF X <= XS[i] THEN
        IF XS[i] > XS[i - 1] THEN
            PiecewiseCurve := YS[i - 1] + (YS[i] - YS[i - 1]) * (X - XS[i - 1]) / (XS[i] - XS[i - 1]);
        ELSE
            PiecewiseCurve := YS[i];
        END_IF;
        RETURN;
    END_IF;
END_FOR;
PiecewiseCurve := YS[last];
END_FUNCTION

FUNCTION_BLOCK Hysteresis
VAR_INPUT
    IN : LREAL;
    ON_AT : LREAL;          (* OUT goes on when IN reaches this, *)
    OFF_AT : LREAL;         (* and off when it reaches this. A drain: ON_AT above OFF_AT, on while
                               the level is high. A heater: ON_AT below OFF_AT, on while it is cold *)
END_VAR
VAR_OUTPUT
    OUT : BOOL;             (* between the two it stays as it was *)
END_VAR
IF ON_AT >= OFF_AT THEN
    IF IN >= ON_AT THEN
        OUT := TRUE;
    ELSIF IN <= OFF_AT THEN
        OUT := FALSE;
    END_IF;
ELSIF IN <= ON_AT THEN
    OUT := TRUE;
ELSIF IN >= OFF_AT THEN
    OUT := FALSE;
END_IF;
END_FUNCTION_BLOCK

FUNCTION_BLOCK BandTrip
VAR_INPUT
    IN : LREAL;
    LOW : LREAL;            (* below this, *)
    HIGH : LREAL;           (* or above this, *)
    DELAY : TIME;           (* for this long: a trip *)
    ARM : BOOL := TRUE;     (* whether it may trip: a protection is armed while what it protects is on *)
    RESET : BOOL;           (* clears the trip, once IN is back in its band *)
END_VAR
VAR_OUTPUT
    OUTSIDE : BOOL;
    TRIP : BOOL;
END_VAR
VAR
    timer : TON;
END_VAR
OUTSIDE := IN < LOW OR IN > HIGH;
timer(IN := OUTSIDE AND ARM, PT := DELAY);
IF timer.Q THEN
    TRIP := TRUE;
ELSIF RESET AND NOT OUTSIDE THEN
    TRIP := FALSE;
END_IF;
END_FUNCTION_BLOCK

FUNCTION_BLOCK Pid
VAR_INPUT
    SP : LREAL;                 (* the setpoint *)
    PV : LREAL;                 (* the measured value: behind a FirstOrderLag when it is noisy *)
    KP : LREAL := 1.0;          (* the gain: units of OUT for a unit of SP - PV. Below 0 for a
                                   process that falls when OUT rises: a cooler, a drain *)
    TI : LREAL;                 (* the integral time, s; 0 or less: no integral *)
    TD : LREAL;                 (* the derivative time, s; 0 or less: no derivative *)
    OUT_MIN : LREAL;            (* OUT stays from OUT_MIN to OUT_MAX *)
    OUT_MAX : LREAL := 100.0;
    MANUAL : BOOL;              (* OUT is MANUAL_OUT; back in automatic it goes on from there *)
    MANUAL_OUT : LREAL;
END_VAR
VAR_OUTPUT
    OUT : LREAL;
    ERR : LREAL;                (* SP - PV *)
    AT_LIMIT : BOOL;            (* OUT is at OUT_MIN or OUT_MAX *)
END_VAR
VAR
    integral : LREAL;
    last_pv : LREAL;
    started : BOOL;
    dt : LREAL;
    p : LREAL;
    d : LREAL;
    step : LREAL;
END_VAR
dt := EMU_DT();
ERR := SP - PV;
p := KP * ERR;
(* The derivative is of the measured value, not of the error: a step of the setpoint gives no
   kick. *)
d := 0.0;
IF started AND TD > 0.0 AND dt > 0.0 THEN
    d := KP * TD * (last_pv - PV) / dt;
END_IF;
last_pv := PV;
started := TRUE;
IF MANUAL THEN
    OUT := LIMIT(OUT_MIN, MANUAL_OUT, OUT_MAX);
    (* What makes the automatic output start at this one. *)
    integral := OUT - p;
ELSE
    IF TI > 0.0 THEN
        step := p * dt / TI;
        (* No wind-up: at a limit the integral goes no further that way, so OUT leaves the limit
           as soon as the error turns. *)
        IF NOT (p + integral + d >= OUT_MAX AND step > 0.0)
           AND NOT (p + integral + d <= OUT_MIN AND step < 0.0) THEN
            integral := integral + step;
        END_IF;
    ELSE
        integral := 0.0;
    END_IF;
    OUT := LIMIT(OUT_MIN, p + integral + d, OUT_MAX);
END_IF;
AT_LIMIT := OUT <= OUT_MIN OR OUT >= OUT_MAX;
END_FUNCTION_BLOCK

FUNCTION_BLOCK HeartbeatCounter
VAR_INPUT
    PERIOD : TIME := T#1s;
    TOP : INT := 999;       (* after TOP comes 1 *)
END_VAR
VAR_OUTPUT
    COUNT : INT;
END_VAR
VAR
    now : TIME;
    due : TIME;             (* when COUNT goes up next *)
    started : BOOL;
END_VAR
now := EMU_TIME();
IF NOT started THEN
    started := TRUE;
    due := now + PERIOD;
ELSIF now >= due THEN
    COUNT := COUNT + 1;
    IF COUNT > TOP THEN
        COUNT := 1;
    END_IF;
    (* From when it was due, not from this scan, which is a little late every time: the counts
       keep their period. After a pause of more than a period, from now. *)
    due := due + PERIOD;
    IF due <= now THEN
        due := now + PERIOD;
    END_IF;
END_IF;
END_FUNCTION_BLOCK

FUNCTION_BLOCK HeartbeatWatchdog
VAR_INPUT
    BEAT : LREAL;           (* the counter a master writes: any change is a sign of life *)
    TIMEOUT : TIME := T#10s;
    ENABLE : BOOL := TRUE;
END_VAR
VAR_OUTPUT
    EXPIRED : BOOL;         (* no change for TIMEOUT *)
END_VAR
VAR
    last : LREAL;
    timer : TON;
END_VAR
timer(IN := ENABLE AND BEAT = last, PT := TIMEOUT);
EXPIRED := timer.Q;
last := BEAT;
END_FUNCTION_BLOCK

FUNCTION_BLOCK StartStopSequencer
VAR_INPUT
    RUN : BOOL;                 (* the order to run, held *)
    TRIP : BOOL;                (* a protection: TRIPPED at once, from any state *)
    RESET : BOOL;               (* TRIPPED to OFF, once TRIP is gone *)
    IDLE : BOOL;                (* the process is at rest: STOPPING may end *)
    START_TIME : TIME := T#3s;  (* from STARTING to RUNNING: what a start switches on and checks *)
    STOP_TIME : TIME := T#10s;  (* the longest STOPPING waits for IDLE *)
END_VAR
VAR_OUTPUT
    STATE : SequenceState;
    ENERGIZED : BOOL;           (* STARTING, RUNNING or STOPPING: the equipment is on *)
    ACTIVE : BOOL;              (* RUNNING: the setpoints apply *)
    FORCED : BOOL;              (* the last stop did not see IDLE in STOP_TIME *)
END_VAR
VAR
    starting : TON;
    stopping : TON;
END_VAR
IF TRIP THEN
    STATE := SEQ_TRIPPED;
END_IF;
CASE STATE OF
    SEQ_OFF:
        IF RUN THEN
            STATE := SEQ_STARTING;
            FORCED := FALSE;
        END_IF;
    SEQ_STARTING:
        IF NOT RUN THEN
            STATE := SEQ_OFF;
        END_IF;
    SEQ_RUNNING:
        IF NOT RUN THEN
            STATE := SEQ_STOPPING;
        END_IF;
    SEQ_STOPPING:
        IF RUN THEN
            STATE := SEQ_RUNNING;
        ELSIF IDLE THEN
            STATE := SEQ_OFF;
        END_IF;
    SEQ_TRIPPED:
        IF RESET AND NOT TRIP THEN
            STATE := SEQ_OFF;
        END_IF;
END_CASE;
starting(IN := STATE = SEQ_STARTING, PT := START_TIME);
IF starting.Q THEN
    STATE := SEQ_RUNNING;
END_IF;
stopping(IN := STATE = SEQ_STOPPING, PT := STOP_TIME);
IF stopping.Q THEN
    STATE := SEQ_OFF;
    FORCED := TRUE;
END_IF;
ENERGIZED := STATE = SEQ_STARTING OR STATE = SEQ_RUNNING OR STATE = SEQ_STOPPING;
ACTIVE := STATE = SEQ_RUNNING;
END_FUNCTION_BLOCK
