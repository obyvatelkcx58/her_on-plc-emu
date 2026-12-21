(* The thermostat of the tests' site: it heats while it is enabled, the window is shut and the
   room is colder than the setpoint. *)

PROGRAM Thermostat
VAR
    heated : BOOL;
END_VAR

heating := enable AND NOT windowOpen AND temperature < setpoint;
IF heating AND NOT heated THEN
    starts := starts + 1;
END_IF;
heated := heating;
scans := scans + 1;
END_PROGRAM
