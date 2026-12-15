(* A pump's drive in the example: one program for both, EMU_INDEX saying which. It runs while the
   station turns its run coil on, follows the speed setpoint along its acceleration ramp, and
   stops at once when it faults: the world's DRIVE_FAULT names the drive that fails. *)

VAR_GLOBAL
    RATED_RPM : LREAL := 1480.0;
    RATED_A : LREAL := 90.0;        (* A at the rated speed *)
    IDLE_A : LREAL := 8.0;          (* A at no load *)
    ACCEL : LREAL := 50.0;          (* % of the rated speed a second *)
END_VAR

PROGRAM Drive
VAR
    ramp : RampLimiter;
    faulted : BOOL;
    target : LREAL;
    share : LREAL;
    hours : LREAL;
END_VAR

ratedSpeed := RATED_RPM;
faulted := DRIVE_FAULT = EMU_INDEX;
IF faulted THEN
    status := 3;
    faultCode := 7;
ELSIF run AND speedSet > 0.0 THEN
    status := 2;
    faultCode := 0;
ELSIF run THEN
    status := 1;
    faultCode := 0;
ELSE
    status := 0;
    faultCode := 0;
END_IF;
CASE status OF
    0: statusText := 'stopped';
    1: statusText := 'ready';
    2: statusText := 'running';
ELSE
    statusText := 'fault';
END_CASE;

(* Running, the motor follows the ramp; a fault stops it at once. *)
IF status = 2 THEN
    target := LIMIT(0.0, speedSet, 100.0);
ELSE
    target := 0.0;
END_IF;
ramp(IN := target, RATE_UP := ACCEL, RATE_DOWN := ACCEL, RESET := faulted);
share := ramp.OUT / 100.0;
speed := share * RATED_RPM;
IF share > 0.0 THEN
    (* A pump's load grows with the cube of its speed. *)
    current := IDLE_A + (RATED_A - IDLE_A) * share * share * share;
    hours := hours + EMU_DT() / 3600.0;
ELSE
    current := 0.0;
END_IF;
runHours := hours;
temperature := ROOM_C + 40.0 * current / RATED_A;
END_PROGRAM
