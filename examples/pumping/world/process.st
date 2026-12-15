(* The world of the example pump station: the tank the pumps fill, what the town draws from it,
   and the pump house. Tests move it through these variables, as world = { DEMAND = 150.0 }. *)

VAR_GLOBAL
    TANK_M3 : LREAL := 5.0;         (* m3: a small tank, so that its level moves in a test's time *)
    TANK_LEVEL : LREAL := 50.0;     (* % *)
    DEMAND : LREAL := 0.0;          (* m3/h the town draws *)
    PUMP_FLOW : LREAL := 200.0;     (* m3/h of a pump at its rated speed *)
    PUMP_RPM : LREAL := 1480.0;     (* its rated speed *)
    DRIVE_FAULT : INT := 0;         (* the drive that fails, 1 or 2; 0 none *)
    NOISE : LREAL := 0.0;           (* how much the flow meter's reading wanders, a share *)
    AMBIENT_C : LREAL := 20.0;
    ROOM_C : LREAL := 20.0;         (* the pump house *)
    FAN_BROKEN : BOOL := FALSE;     (* the fan's motor protection trips *)
    INFLOW : LREAL;                 (* m3/h the pumps deliver *)
END_VAR

PROGRAM Process
VAR
    dt : LREAL;
    heat : LREAL;
    cooling : LREAL;
END_VAR

dt := EMU_DT();
INFLOW := (PUMP_1.speed + PUMP_2.speed) / PUMP_RPM * PUMP_FLOW;
TANK_LEVEL := LIMIT(0.0, TANK_LEVEL + (INFLOW - DEMAND) * dt / 3600.0 / TANK_M3 * 100.0, 100.0);

(* The pump house warms with the motors that run; the fan takes the heat out. *)
heat := (PUMP_1.current + PUMP_2.current) / 180.0 * 0.1;
IF VENT.fanRun THEN
    cooling := 0.05;
ELSE
    cooling := 0.005;
END_IF;
ROOM_C := ROOM_C + (heat - cooling * (ROOM_C - AMBIENT_C)) * dt;
END_PROGRAM
