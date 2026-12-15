(* The flow meter of the example: what the pumps deliver, from the world, with the noise of a real
   instrument when the world's NOISE is set. *)

VAR_GLOBAL
    PIPE_AREA : LREAL := 0.0314;    (* m2: a pipe of 200 mm *)
END_VAR

PROGRAM FlowMeter
VAR
    volume : LREAL;                 (* m3 *)
END_VAR

flow := INFLOW * (1.0 + NOISE * (EMU_RANDOM() - 0.5));
velocity := INFLOW / 3600.0 / PIPE_AREA;
volume := volume + INFLOW * EMU_DT() / 3600.0;
total := volume;
status := BOOL_TO_UINT(INFLOW < 0.1);
END_PROGRAM
