(* The station controller of the example. Two pumps, each behind a drive of its own, fill a tank
   that a town draws from; a flow meter measures what they deliver. The master sets a flow
   (controlMode 0), or lets the level run the pumps (controlMode 1): they start when the level
   falls to levelStart and stop when it reaches levelStop. The controller takes the station
   through its states, checks the values a master writes, stops the pumps when the tank runs dry,
   alternates the pump that starts first, and shares the flow among the pumps it has. The values
   of its map (maps/station.toml) are its variables by name; the flow meter's and the drives' are
   FLOWMETER.flow and PUMP_1.speedSet; the tank's level is the world's. The function blocks are
   the emulator's library lib:control (resources/st/control.st of its source). *)

VAR_GLOBAL
    PUMP_CAPACITY : LREAL := 200.0;     (* m3/h of one pump at full speed *)
    FLOW_MAX : LREAL := 400.0;          (* m3/h: both pumps *)
    LEVEL_FLOW : LREAL := 300.0;        (* m3/h in level mode, while the tank fills *)
    START_TIME : TIME := T#2s;          (* from STARTING to RUNNING: valves open, pumps primed *)
    STOP_TIME : TIME := T#10s;          (* the longest STOPPING waits for the pumps to stop *)
    DRY_RUN_TIME : TIME := T#2s;        (* below levelLowLow this long with a pump running: a trip *)
END_VAR

PROGRAM Station
VAR
    sequencer : StartStopSequencer;
    ramp : RampLimiter;
    dryRunTrip : BandTrip;
    beat : HeartbeatCounter;
    watchdog : HeartbeatWatchdog;
    reset : R_TRIG;
    flowEnd : F_TRIG;
    flowTaken : LREAL;          (* the last valid values *)
    modeTaken : UINT;
    filling : BOOL;             (* level mode: the tank fills from levelStart up to levelStop *)
    target : LREAL;
    ok1 : BOOL;
    ok2 : BOOL;
    healthy : INT;
    pumps : INT;
    run1 : BOOL;
    run2 : BOOL;
    trip : BOOL;
END_VAR

beat();
heartbeat := beat.COUNT;

(* What the instruments show. pumpSpeed is an array of the map: a value a pump. *)
level := TANK_LEVEL;
flow := FLOWMETER.flow;
pumpSpeed[1] := PUMP_1.speed;
pumpSpeed[2] := PUMP_2.speed;

(* A value out of its range is not taken: it reads back the last valid one, and the flag stays
   until a reset. *)
IF flowSet >= 0.0 AND flowSet <= FLOW_MAX THEN
    flowTaken := flowSet;
ELSE
    flowSet := flowTaken;
    setpointRejected := TRUE;
END_IF;
IF controlMode <= 1 THEN
    modeTaken := controlMode;
ELSE
    controlMode := modeTaken;
    setpointRejected := TRUE;
END_IF;
IF runCmd > 1 THEN
    runCmd := 0;
    setpointRejected := TRUE;
END_IF;

(* Protection: a trip clears on a reset once its cause is gone. *)
reset(CLK := resetCmd <> 0);
resetCmd := 0;
dryRunTrip(IN := level, LOW := levelLowLow, HIGH := 1000.0, DELAY := DRY_RUN_TIME,
           ARM := pumpsRunning > 0, RESET := reset.Q);
dryRun := dryRunTrip.TRIP;
IF emergencyStop THEN
    emergency := TRUE;
ELSIF reset.Q THEN
    emergency := FALSE;
END_IF;
IF reset.Q THEN
    setpointRejected := FALSE;
END_IF;
levelHighAlarm := level >= levelHigh;
trip := dryRun OR emergency;

watchdog(BEAT := heartbeatIn, TIMEOUT := DINT_TO_TIME(UINT_TO_DINT(watchdogTime) * 1000),
         ENABLE := watchdogTime > 0);
watchdogExpired := watchdog.EXPIRED;

sequencer(RUN := runCmd = 1, TRIP := trip, RESET := reset.Q, IDLE := ramp.OUT < 1.0,
          START_TIME := START_TIME, STOP_TIME := STOP_TIME);
state := sequencer.STATE;
(* A trip drops the order to run: the station starts again on a new one, after a reset. *)
IF sequencer.STATE = SEQ_TRIPPED THEN
    runCmd := 0;
END_IF;
running := sequencer.ACTIVE;
tripped := sequencer.STATE = SEQ_TRIPPED;
stopForced := sequencer.FORCED;

(* The flow: the master's, or the level's. In flow mode a master that stops talking stops the
   pumps; in level mode the station keeps the tank on its own. *)
IF level <= levelStart THEN
    filling := TRUE;
ELSIF level >= levelStop THEN
    filling := FALSE;
END_IF;
IF NOT sequencer.ACTIVE THEN
    target := 0.0;
ELSIF modeTaken = 1 THEN
    target := SEL(filling, 0.0, LEVEL_FLOW);
ELSIF watchdogExpired THEN
    target := 0.0;
ELSE
    target := flowTaken;
END_IF;

(* What the drives that have not faulted can give. *)
ok1 := PUMP_1.status <> 3;
ok2 := PUMP_2.status <> 3;
healthy := BOOL_TO_INT(ok1) + BOOL_TO_INT(ok2);
pumpFault := healthy < 2;
target := MIN(target, INT_TO_LREAL(healthy) * PUMP_CAPACITY);
ramp(IN := target, RATE_UP := rampRate, RATE_DOWN := rampRate,
     RESET := sequencer.STATE = SEQ_TRIPPED);
flowCmd := ramp.OUT;

(* The lead pump runs alone up to its capacity, the other one joins above it. After each stop the
   other pump leads, so that both wear alike; a pump that faults hands the lead over. *)
flowEnd(CLK := ramp.OUT > 0.0);
IF leadPump < 1 OR leadPump > 2 THEN
    leadPump := 1;
ELSIF flowEnd.Q THEN
    leadPump := 3 - leadPump;
END_IF;
IF leadPump = 1 AND NOT ok1 AND ok2 THEN
    leadPump := 2;
ELSIF leadPump = 2 AND NOT ok2 AND ok1 THEN
    leadPump := 1;
END_IF;
IF ramp.OUT <= 0.0 OR healthy = 0 THEN
    pumps := 0;
ELSIF ramp.OUT <= PUMP_CAPACITY OR healthy = 1 THEN
    pumps := 1;
ELSE
    pumps := 2;
END_IF;
IF pumps > 0 THEN
    speedCmd := ramp.OUT / (INT_TO_LREAL(pumps) * PUMP_CAPACITY) * 100.0;
ELSE
    speedCmd := 0.0;
END_IF;
run1 := pumps = 2 OR (pumps = 1 AND leadPump = 1);
run2 := pumps = 2 OR (pumps = 1 AND leadPump = 2);
PUMP_1.run := run1;
PUMP_2.run := run2;
PUMP_1.speedSet := SEL(run1, 0.0, speedCmd);
PUMP_2.speedSet := SEL(run2, 0.0, speedCmd);
pumpsRunning := BOOL_TO_UINT(PUMP_1.status = 2) + BOOL_TO_UINT(PUMP_2.status = 2);
END_PROGRAM
