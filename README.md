# her_on-plc-emu

A PLC emulator for testing Modbus masters (SCADA, gateways, data collectors), over TCP and over
serial lines, against devices that answer the way real controllers do.

A plain Modbus simulator answers whatever it is asked. A controller does not: it refuses an address
its memory does not have, has a word order of its own, serves requests between two scans of its
program, takes so many connections and no more, and its values move because a program moves them.
`plc-emu` runs the device's program, in IEC 61131-3 Structured Text or Instruction List, or drawn
in ladder, function blocks or a sequential function chart and exported as PLCopen XML, behind a
register map, with the "vendor" of a family of controllers on the wire.

- **Programs**: Structured Text (ST) and Instruction List (IL), run once a scan, at an interval or
  on an event; ladder (LD), function block diagram (FBD) and sequential function chart (SFC) from
  PLCopen XML, converted to Structured Text.
- **Register maps** in TOML: Modicon addresses, data types, scale and offset, access, ranges, bit
  fields, alarms, and arrays of values.
- **Vendors**: generic, Schneider Electric Modicon, Rockwell Logix, GE Fanuc / PACSystems,
  Siemens S7, Beckhoff TwinCAT, Advantech ADAM, CODESYS, OpenPLC: word order, memory, what a gap or
  a write out of range gets, connections, when a request is served, timing, and the processor: a
  scan takes as long as it would on the real one.
- **Modbus TCP and RTU**: a device listens at an address, or is on a serial line, of a real port or
  of a pseudo-terminal that needs no hardware.
- **A world**: programs that simulate the process the devices control, and that tests move.
- **Scenario tests** in TOML, run through Modbus as a master would, in real time or in a
  simulated one, in which minutes of a process take a moment and every run goes the same way.
- **A REST API** to read the devices, set and force values, poke variables and inject faults.
- **A probe** that measures a real controller with reads only, to calibrate a vendor.

## Contents

- [her\_on-plc-emu](#her_on-plc-emu)
  - [Contents](#contents)
  - [Quick start](#quick-start)
  - [Sites](#sites)
  - [Serial lines](#serial-lines)
  - [Register maps](#register-maps)
  - [Programs](#programs)
  - [Vendors](#vendors)
  - [Timing and the probe](#timing-and-the-probe)
  - [Real time](#real-time)
  - [A site in parts](#a-site-in-parts)
  - [Scenario tests](#scenario-tests)
  - [REST API](#rest-api)
  - [The example](#the-example)
  - [Development](#development)
  - [License](#license)

## Quick start

```bash
make release                                   # target/release/plc-emu
target/release/plc-emu run examples/pumping/site.toml
```

The example's devices listen on `127.0.0.1:5020` to `5023`; read them with any Modbus TCP master,
and look at them through the REST API:

```bash
curl -s http://127.0.0.1:8080/api/devices
curl -s http://127.0.0.1:8080/api/devices/station/points
```

Or in a container, with Docker or Podman and no Rust on the host:

```bash
make docker-run                             # builds the image, plc-emu, and runs the example in it
make docker-run SITE=path/to/site.toml      # another site of this repository
docker run --rm --network host -v "$PWD:/app:z" plc-emu run site.toml    # a site of any folder
```

`make` takes the first compose that works: `docker compose`, `docker-compose` (the old one in
Python too), `podman compose` or `podman-compose`; `COMPOSE="podman compose"` names one. The
container is on the host's network, so the devices listen where the site says. A pseudo-terminal
(`pty:`) of a serial line stays inside the container.

The commands:

| Command | What it does |
| --- | --- |
| `plc-emu run SITE` | Runs a site: its devices on the network, their programs, the world, the REST API; `--cpu`, `--priority`, `--spin` and `--lock-memory` set its scans for [real time](#real-time); `--split` runs it in [several processes](#a-site-in-parts), and `--only` with `--link` or `--join` on several hosts |
| `plc-emu check FILE...` | Reads a site, or program files (`.st`, PLCopen `.xml`), and says what is wrong; runs nothing |
| `plc-emu test SCENARIO...` | Runs scenario tests, each against its site on free ports; `--time simulated` or `--time real` runs them all so; `--report FILE` writes how it went as JSON |
| `plc-emu probe ADDRESS` | Measures a real controller with reads only (functions 1, 2, 3, 4, 17 and 43) |
| `plc-emu vendors [NAME]` | Lists the built-in vendor hw specs, or prints one |
| `plc-emu libraries [NAME]` | Lists the built-in libraries of function blocks, or prints one |
| `plc-emu convert FILE` | Prints the Structured Text a PLCopen XML file converts to, or the Instruction List a file of Structured Text does ([Programs](#programs)); `--to il` takes PLCopen XML to IL too |

## Sites

A site is one TOML file: the devices, what each of them runs, and the world they sit in. Paths in
it are relative to the file.

```toml
[site]
name = "demo"
http = "127.0.0.1:8080"          # the REST API; left out, there is none
seed = 1                          # jitter and EMU_RANDOM() draw the same numbers every run
time_scale = 1.0                  # 10: ten seconds of the process pass in one
map_keys = ["tag"]                # keys the maps carry for another program: taken in silence
retain = "state/retain.json"      # where `plc-emu run` keeps what outlives it; left out, every
                                  # start is a cold one

[world]                           # programs that simulate the process, not a device
programs = ["world/process.st"]
scan = "100ms"

[[devices]]
name = "plc"
listen = "0.0.0.0:5020"           # Modbus TCP
serial = { port = "/dev/ttyUSB0" }   # Modbus RTU, beside listen or in its place: see Serial lines;
                                  # without the two the device is not on the network
unit_id = 1
vendor = "schneider-modicon" # a built-in one, or a file
maps = ["maps/plc.toml"]
programs = ["lib:control", "st/plc.st"]  # Structured Text, PLCopen XML, or a built-in library
scan = "50ms"                     # left out, the tasks' interval or the vendor's scan;
                                  # 0: cyclic, the next scan as soon as the last one ends
params = { FLOW_MAX = 400.0 }     # global variables of the programs, set from here
initial = { level = 55.0 }        # values of the map at start; an array's name sets every
                                  # element, "arr[3]" one
access = { flow = "read-write" }  # what a master may do, against the map
overrides = { timing = { delay = "5ms" }, clock = { offset = -2.5 } }   # of the vendor
replicate = 3                     # plc-1, plc-2, plc-3, at unit ids 1, 2 and 3
on_fault = "stop"                 # a program error stops the device (stop), or is logged (continue)
```

A replicated device is one program for all its copies; `EMU_INDEX` tells a copy which it is,
from 1, and `EMU_UNIT_ID` its unit id. The copies share an address and differ by unit id, as
devices behind a gateway do: from `unit_id = 10`, three copies are at unit ids 10, 11 and 12,
while `EMU_INDEX` is 1, 2 and 3. Or they take a port each with `replicate_by = "port"`, and all
have the same unit id. A copy finds its own element of an array by `EMU_INDEX`, which does not
change with the addresses.

## Serial lines

A device with `serial` answers Modbus RTU. Devices that name the same port share its line, each
with a unit id of its own, as on an RS-485 bus:

```toml
[[devices]]
name = "drive"
serial = { port = "/dev/ttyUSB0", baud = 9600, parity = "none", stop_bits = 1 }
unit_id = 11
replicate = 3                     # unit ids 11, 12 and 13 on one line
```

Only `port` is a must. What is left out is as the Modbus specification has it: 19200 baud, `even`
parity (or `odd`, or `none`), and 1 stop bit, 2 without parity.

The maps, the programs and the vendor do what they do over TCP, but for what a serial line has
no place for: a device answers to its own unit id alone, whatever its vendor says of others,
and `connections` does not count. A write to unit id 0 reaches every device of the line, and none
answers it. A request with a wrong CRC gets no answer.

**Without hardware.** The port `pty:PATH` is a pseudo-terminal, which the emulator makes when it
starts: a master on the same host opens PATH (relative to the site's file) as it would a serial
port. An answer takes as long as it would on a wire of that baud rate. There is no parity bit, and
some masters, those in Python among them, cannot open a pseudo-terminal with one: let them use
none, whatever the site says. Windows has no pseudo-terminals.

```toml
serial = { port = "pty:run/bus" }
```

**On a real port.** The emulator needs the right to open it, on most Linux systems the group
`dialout`, and takes it for itself alone. In Docker give the container the port and its group:
`--device /dev/ttyUSB0 --group-add $(stat -c %g /dev/ttyUSB0)`. A port that cannot take the baud
rate, the parity or the stop bits is an error when the emulator starts. One is the pseudo-terminal
of another program, such as `socat`: it has no parity bit, so give it `parity = "none"`. An RS-485
adapter has to turn from hearing to sending by itself, as those on USB do, and must not give the
emulator its own answers back: turn its echo off. When an adapter is pulled out, the log says so,
the devices of its line answer no more and the rest of the site goes on; start the emulator again
once it is back.

A [scenario](#scenario-tests) puts each line on a pseudo-terminal of its own, so a test needs no
hardware and does not touch any, and asks a device that has no `listen` over RTU.

## Register maps

One TOML file per type of device, one line per value:

```toml
[map]
name = "Pump station"
byte_order = "CDAB"  # of every value that does not say; the vendor's if left out
address_base = 1     # 1: 40001 is holding register 0 on the wire; 0: it is register 1

[points]
flow       = { address = 40120, type = "float32", unit = "m3/h" }
level      = { address = 41059, type = "uint16", scale = 0.1, unit = "%" }
speedLimit = { address = 41100, type = "float32", unit = "%", access = "read-write", min = 0, max = 100 }
alarms     = { address = 41060, type = "uint16", alarm = true }
runCmd     = { address = 17, type = "bool", access = "read-write" }        # coil 17
doorOpen   = { area = "discrete-input", register = 3, type = "bool" }     # the area by name
version    = { address = 41200, type = "uint16", initial = 3 }             # held from the start
energy     = { address = 30200, type = "float32", unit = "kWh", retain = true }   # kept over a stop
serial     = { address = 41201, type = "string", length = 16, initial = "PS-0001" }
arr  = { address = 42001, type = "uint16", scale = 0.001, unit = "V", count = 16 }   # an array
moduleTemp = { address = 43001, type = "int16", count = [4, 8], stride = [100, 2] }  # of two dimensions

[bits]
pumpFault = { source = "alarms", bits = 0, alarm = true }
levelBand = { source = "alarms", bits = "6-7", labels = ["Normal", "Low", "Very low", "Empty"] }
```

- Addresses follow the Modicon convention: `4xxxx` holding registers, `3xxxx` input registers,
  `1xxxx` discrete inputs, below 10000 coils; six digits above 9999 (`410000`). Or name the area
  and give the register as it goes on the wire.
- Types: `bool`, `int8`, `uint8`, `int16`, `uint16`, `int32`, `uint32`, `int64`, `uint64`,
  `float32`, `float64`, `string`. The engineering value is `raw * scale + offset`.
- An `int8` or a `uint8` takes a register and is its low byte; a program sees a `SINT` or a
  `USINT`. Below 0 an `int8` fills the high byte with ones, so that a master that takes the
  register as an `int16` reads the same number; what a master writes in the high byte does not
  count.
- A `string` is text, two characters a register, the first in the high byte, padded with NUL:
  `length` says how many characters it holds. A program sees it as a `STRING`.
- `initial`: what a value holds when the device starts, 0 or no text when left out. A number,
  `true` or `false`, or the text of a string; a site's `initial` overrides it.
- `access`: `read` (the default), `read-write` or `write`; `min` and `max` bound what a master may
  write, and the vendor says what a value out of range gets.
- `retain = true`: the value outlives the emulator, where the site names a file to keep such
  values in (`retain` in `[site]`): a setpoint a device stores, a counter that goes on.
- `count` makes a point an array: so many values of its type, one after another from its address.
  Each is a value of its own for a master, a test and the REST API, `arr[1]` to
  `arr[16]`, and together they are an `ARRAY[1..16]` for a program. `stride` says how many
  registers lie from one value to the next where others lie in between; left out, the values are
  packed. More dimensions take a list each, the outermost first: `moduleTemp[2,5]` is the fifth
  module of the second rack, the racks 100 registers apart and the modules 2. `first` is the
  index of the first value, 1 when left out. What else the point says holds for each value.
- Bit fields are values of their own, written by programs and read by masters. A bit field of an
  array is an array: `cellFault[3]` is the bit of `cellStatus[3]`.
- Keys only a client has a use for (`deadband`, `refresh`) pass in silence; any other unknown key
  is a note of `plc-emu check`, unless the site lists it in `map_keys`: a map file shared with
  another program may carry keys of its own.

## Programs

A device runs its programs once a scan, holding its memory for the length of the scan so that a
master never reads half of one. A program reaches outside itself by name:

- the values of its device's maps, by their names (in any case; anything but letters and digits
  written `_`), in engineering units; an array of the map is an array, `arr[i]`;
- its device's memory, by direct address (`%MW100`, `x AT %MD10 : REAL`), where the vendor
  says; an array there takes one value of the address's size after another
  (`log AT %MW200 : ARRAY[0..9] OF INT`), and an array of `BOOL` at a bit one bit after another
  (`flags AT %MX300.0 : ARRAY[0..31] OF BOOL`);
- the world's global variables, and the members of its structures and function blocks by name
  (`tank.level`, `beat.Q`);
- another device's values, as `DEVICE.NAME`: `pump_2.speed`;
- `EMU_INDEX`, which copy of a replicated device it runs in, from 1 (1 for a device that is not
  replicated), and `EMU_UNIT_ID`, its unit id; [Sites](#sites) shows how the two differ.

**Structured Text.** Programs, function blocks and functions; `VAR`, `VAR_INPUT`, `VAR_OUTPUT`,
`VAR_IN_OUT`, `VAR_TEMP`, `VAR_EXTERNAL`, `VAR_GLOBAL`, with `CONSTANT`, `AT` and initial values,
and inputs of `R_EDGE` or `F_EDGE`, which a function block sees as the edge of what it is given;
the elementary types, `ULINT` up to 2^64 - 1, `LTIME` to the nanosecond, `CHAR`, `WCHAR` and
`UCHAR` among them, arrays, structures, enumerations and types that name values of an integer
(`Colors : DWORD (Red := 16#FF0000, Green := 16#00FF00)`), whose values a program may name with
their type (`Mode#RUN`), a type's initial value being that of its variables (`Level : INT := 5`);
a bit or another part of an integer, `w.3` or `w.%X3`, `w.%B1`, `d.%W0`; every statement, and
`ASSERT`; the standard functions, typed (`ADD_INT`, `LREAL_TRUNC_DINT`) or not, with those on
binary coded decimal (`BCD_TO_INT`, `INT_TO_BCD`, `WORD_BCD_TO_INT` and the like), on the order of
bytes (`TO_BIG_ENDIAN`, `FROM_BIG_ENDIAN`, `BIG_ENDIAN_TO_DINT`, the same of `LITTLE_ENDIAN`, the
emulator's own order) and on whether a value is one (`IS_VALID` of a `REAL`, `IS_VALID_BCD`); the
standard function blocks (`TON`, `TOF`, `TP`, `R_TRIG`, `F_TRIG`, `CTU`, `CTD`, `CTUD`, `SR`,
`RS`, `RTC`, `SEMA`, `MUTEX`), the counters and the timers typed too (`CTU_DINT`, `CTD_ULINT`,
`TON_LTIME`), their parameters by their long names as well (`RESET`, `LOAD`, `SET1`, `RESET1`);
and `CONFIGURATION` blocks for the resources and their tasks, with `VAR_CONFIG`, which gives a
variable of a program its initial value or its address (where it, or a member of its structure, is
declared `AT %I*`), and `VAR_ACCESS`, of a configuration or of a program, names by which the REST
API and the tests reach a variable, `READ_ONLY` unless declared `READ_WRITE`. A member of a
structure may say where it lies in it (`AT %B2`, `AT %X3.0`), and those of a `STRUCT OVERLAP` share
the bytes they have in common, such as a `REAL` and its two `WORD`s.

**Numbers and conversions.** A result of `REAL` values is a `REAL`, with its 7 digits, and one of
`LREAL` values an `LREAL`; a literal beside a `REAL` is one too. `REAL_TO_INT` goes to the nearest
number, from halfway to the even one (2.5 to 2, 3.5 to 4), and `TRUNC` cuts. `REAL_TO_DWORD`,
`LREAL_TO_LWORD` and back copy the bits; `WORD_TO_BOOL` takes the lowest one. `-` and `NOT` bind
before `**`: `-2.0 ** 2` is 4. A variable of a subrange, `Percent : INT (0..100)`, starts at its
lowest value, and one outside it stops the program.

**What is checked when the programs are read.** The types of operators, conditions, `CASE`, `FOR`,
arguments and assignments (`level + 'x'`, `IF T#1s THEN`), constant indexes, `EXIT` outside a loop,
a call that leaves out a `VAR_IN_OUT`, or, written without names, any input. A mistake is an error
at its line, before the device starts; only what depends on values waits for the program to get
there: a division by zero, an index, a subrange, a reference to nothing.

**Strings.** `STRING`, `WSTRING` (UTF-16) and `USTRING` (UTF-8, literals `U#'déjà'` or
`USTRING#'...'`), each of any length up to 32767 characters, or of the one declared, `STRING[20]`,
past which what is stored is cut. `s[1]` is the first character, a `CHAR`, to read and to write.
`LEN` counts characters, `LEN_CODE_UNIT` the bytes or the 16-bit units they take, and `LEN_MAX` what
the string has room for. `STRING_TO_ARRAY_OF_BYTE`, `WSTRING_TO_ARRAY_OF_BYTE` and
`USTRING_TO_ARRAY_OF_BYTE` give the bytes of a string, Latin-1 (`?` for what it has not), UTF-16 low
byte first or UTF-8, as many as the array they go into holds (`bytes :=
STRING_TO_ARRAY_OF_BYTE(s)`, or `STRING_TO_ARRAY_OF_BYTE(s, bytes)`), and `ARRAY_OF_BYTE_TO_STRING`
and its kin the string of bytes, up to the first 0.

**Objects and references.** A function block `EXTENDS` another, `IMPLEMENTS` interfaces and has
`METHOD`s; a `CLASS` is one with methods only. A method called through an interface, or on a
block that others extend, is that of what the object is. A block runs its own body, and `SUPER()`
the body of the one it extends; `THIS^` and `SUPER^` name the object. `ABSTRACT`, `FINAL` and
`OVERRIDE` are checked, and so are `PUBLIC`, `PROTECTED`, `PRIVATE` and `INTERNAL`, public when
none is declared. A method that takes the place of an inherited one has its parameters and its
access, and in a class it says `OVERRIDE`; what is `PRIVATE` is not inherited. `NAMESPACE`, one in
another or not, qualifies the names in it, and `USING` brings them in; what is in a
`NAMESPACE INTERNAL` is for the namespace around it alone. A property is a pair of methods,
`PROPERTY_GET Level : INT` and `PROPERTY_SET Level : INT` (which finds the value in `Level`): `n :=
tank.Level` calls the one, `tank.Level := 5` the other.

`REF_TO` and `POINTER TO` refer to a variable: `REF()` or `ADR()` gives the reference, `^` follows
it, `REF=` sets it, and `?=` sets it to an object if the object is of its type, `NULL` if not.
`__ISVALIDREF` says whether a reference refers to anything and `SIZEOF` how many bytes a variable
takes; a pointer moves along its array with `+` and `-`. Following `NULL`, a variable of a call
that has ended or a pointer past its array stops the program with an error. A `VAR_IN_OUT` is its
argument itself, not a copy, and one of `ARRAY[*]`, as an input, takes an array of any length,
with `LOWER_BOUND` and `UPPER_BOUND`.

```
FUNCTION_BLOCK Pump EXTENDS Drive          (* Drive IMPLEMENTS IStartable *)
    VAR_INPUT fault : BOOL; END_VAR
    METHOD OVERRIDE Start : BOOL
        Start := NOT fault AND SUPER^.Start();
    END_METHOD
END_FUNCTION_BLOCK

drive := pumps[1];       (* drive : IStartable *)
drive.Start();           (* Pump.Start *)
next REF= pumps[2];      (* next : REF_TO Pump *)
next^.Start();
```

**Tasks.** Programs without a configuration run in every scan, in the order of their files. With
one, a task runs its programs at its `INTERVAL`, in every scan if it has none, or on an event:

```
TASK Fast(INTERVAL := T#20ms, PRIORITY := 1);
TASK OnStart(SINGLE := startCmd, PRIORITY := 0);
```

An instance of a function block may have a task of its own, apart from its program's:
`PROGRAM main WITH Slow : Main(counter WITH Fast)`. A configuration may have several resources, each
with global variables, tasks and programs of its own; all of them run in the scan of the device,
and no task interrupts a program of another resource. Where two have something of one name, it is
`Left.level` and `Right.level` to the site, to the REST API and to the tests.

A task with an interval runs at the scan of the device nearest to each of its moments. `startCmd`,
a global variable, a value of the map or a direct address, is looked at once a scan, before the
programs run: each time it goes on, the task's programs run once. A task with an `INTERVAL` too
also runs them at that interval while it is off. Of the programs due in the same scan those of the
task with the lowest `PRIORITY` run first (0 is the highest); those of the same priority, and after
them those whose task states none, run in the order of the configuration.

A program of a higher priority interrupts one of a lower that runs, as on a controller, between
two of its statements: when the `SINGLE` variable of its task goes on, or when the moment of its
interval comes. The moment within a scan is the hardware's: what the instructions so far take the
processor of the device's `[hardware]` (see [how long a scan takes](#timing-and-the-probe)).
Without processor times a scan takes no time, and only an event interrupts. When a program that
interrupts another fails, the device stops, or with `on_fault = "continue"` the one it
interrupted goes on.

A `MUTEX` is held by one program at a time: `m.LOCK()` (or `MUTEX_LOCK(m)`) takes it, again for
the program that holds it already, `m.UNLOCK()` gives it back once for each time, and `m.TRYLOCK()`
takes it only if it is free; `m.LOCK_COUNT` says how often it is held. A `SEMA` counts, from 0:
`s.RELEASE()` adds one, `s.ACQUIRE()` takes one, `s.TRY_ACQUIRE()` only if there is one, and
`s.COUNT` says how many there are; the functions `SEMA_RELEASE(s)` and the like do the same. Each
says whether it did it. No task interrupts a program that holds a mutex, or that has acquired from
a semaphore in this run of it; a program cannot wait, as on a controller, so `LOCK` of a mutex that
another holds, and `ACQUIRE` of a semaphore at 0, stop it with an error that says so.

**Dates and times of day.** `DATE`, `TIME_OF_DAY` (`TOD`) and `DATE_AND_TIME` (`DT`), to the
millisecond and without a time zone, with their literals: `D#2026-12-16`, `TOD#14:30:00`,
`DT#2026-12-16-14:30:00`. A date and time, or a time of day, plus or minus a `TIME` is one again,
a time of day round midnight; two of a kind compare, and their difference is a `TIME`
(`ADD_DT_TIME`, `SUB_TOD_TOD` and the like do the same). `CONCAT_DATE_TOD`, `CONCAT_DATE`,
`CONCAT_TOD` and `CONCAT_DT` put one together, `SPLIT_DATE`, `SPLIT_TOD` and `SPLIT_DT` take it
apart, `DAY_OF_WEEK` is 0 on a Sunday. `DT_TO_DATE` and `DT_TO_TOD` give the two halves; as a
number a date and a date and time are the seconds since 1970 and a time of day the milliseconds
since midnight, so `TO_DT(EMU_UNIX())` is the device's clock and `DT_TO_UDINT(now)` fits a
register. Only a conversion turns one into a number, or into another kind. `LTIME`,
`LTIME_OF_DAY` (`LTOD`) and `LDATE_AND_TIME` (`LDT`) are the same to the nanosecond (`LTIME#1ms5ns`,
`LTOD#14:30:00.000000005`); `LDATE` is a `DATE`, and `LTIME_TO_TIME` comes to the nearest
millisecond.

```
now := TO_DT(EMU_UNIX());
SPLIT_DT(now, HOUR => hour, MINUTE => minute);
night := DT_TO_TOD(now) >= TOD#22:00:00 OR DT_TO_TOD(now) < TOD#06:00:00;
```

**RETAIN.** The variables of a `VAR RETAIN` or `VAR PERSISTENT` block, of a program or global,
keep their values through a warm restart (`POST /api/devices/{name}/restart`), as the device's
memory does: the other variables take their initial values again. A cold restart (`/reset`) gives
every variable its initial value. `/reload` reads the program files again and keeps the value of
each retained variable that the new programs still declare retained.

When the emulator itself stops, a controller's power cut, nothing is kept unless the site names a
file for it: `retain = "state/retain.json"` in `[site]`. `plc-emu run` then keeps there the
retained variables of the programs, the world's among them, and the values of the maps marked
`retain = true`. It reads the file when it starts, once every value has its initial value, so a
kept value wins over `initial`; it writes it when a kept value has changed, at most once a second,
and when it stops, on Ctrl-C or on the `SIGTERM` of `docker stop`. What the maps and the programs
no longer keep is left out. The file is JSON, values by name, and may be edited while the emulator
does not run; remove it for a cold start, and in a container put it on a volume. A [site in
parts](#a-site-in-parts) has one file too, for all of them. `plc-emu test`
neither reads nor writes it: a test starts from the same values every run. A variable at a direct
address (`AT %MW10`) is the device's memory: the point of the map that lies there keeps it.

**Instruction List.** The body of a program, a function block or a function that begins with an
operator of IL, or with a label, is in IL, in a program file as in PLCopen XML:

```
        LD     startCmd
        OR     running
        ANDN   stopCmd
        ST     running
        CAL    fan(IN := running, PT := T#30s)
```

It is converted to Structured Text: every operator of the standard with its modifiers (`N`, `C`,
`(`), one a line, `ST?` for a cast, function blocks called with `CAL` or by an input (`CU counter`),
functions and methods with operands or with named parameters, labels, and jumps forwards and
backwards. The transitions and the actions of a chart may be in IL too. A mistake is an error at
the line of its instruction; in PLCopen XML it leaves the body empty, with a warning that says
where. A result worked out from a value of the map, whose type only the device knows, cannot be
used any further after a call or at a label: store it in a variable first.

`plc-emu convert` goes the other way: it writes every body of a file of Structured Text in IL, in
its place, and keeps the rest of the file as it is. The IL does the same and is no copy of the
text: the comments inside a body are left out, and literals are written anew, `16#FF` as `255`. An
`IF`, a `CASE` and the loops become jumps to labels, and a `FOR` keeps its end and its step in
variables of its own when they are not constants. What IL has no instruction for stays Structured
Text, with a warning: a body with `REF=` as it is, and a part of what a call gives (`f(x).y`) as the
operand of an `LD`, which the emulator reads and other tools may not.

**Ladder and function block diagram.** PLCopen XML (TC6 0201), the format Beremiz and OpenPLC
Editor keep projects in and that CODESYS, TwinCAT and others export, is converted to Structured
Text: every rung or network becomes statements, contacts `AND`, parallel branches `OR`, coils
assignments, `S` and `R` coils an `IF`, functions expressions, function blocks calls, edges a
hidden `R_TRIG` or `F_TRIG`, and a jump goes to its label, forwards or backwards. `plc-emu convert`
shows the result.

**Sequential function chart.** The charts (SFC) of the same files are converted too, in programs and
function blocks: alternatives, branches that run at once, jumps, macro steps, named transitions and
actions in Structured Text, IL, ladder or function blocks, and every qualifier of the standard (`N`,
`R`, `S`, `L`, `D`, `P`, `SD`, `DS`, `SL`, `P1`, `P0`). A step is a variable of its name: `Fill.X`
says whether it is active and `Fill.T` for how long it has been, to the program, to a scenario and
to the REST API; the steps inside a macro step are steps like the others, with names of their own.
In a scan the transitions are decided first, then the steps change, then the actions run, so a step
is active for at least a scan. Among alternatives the transition with the lowest `priority` wins,
then the leftmost. An action's body runs while the action is on, without the one more scan that some
controllers give it after it goes off. A chart that is not drawn right, or that has a mistake in its
IL, is left empty, with a warning that says why.

A chart is written in a program file too, as the body of a program or a function block, and runs
the same way; an action is a variable where no `ACTION` of that name is, and among alternatives
the transition of the lowest `PRIORITY` wins, then the first:

```
INITIAL_STEP Idle: END_STEP
STEP Fill: pump(N); filling(S); alarm(D, T#30s); END_STEP
STEP Full: filling(R); END_STEP
TRANSITION FROM Idle TO Fill := level < 40.0; END_TRANSITION
TRANSITION full (PRIORITY := 1) FROM Fill TO Full := level >= 80.0; END_TRANSITION
TRANSITION FROM Full TO Idle := level < 40.0; END_TRANSITION
ACTION pump: speed := 1500.0; END_ACTION
```

**Beyond the standard.** Some of what the standard refuses runs here, for programs written for the
tools that take it; others may refuse it:

- conversions that may lose something, without a function: a `REAL` into an `INT`, a `DINT` into an
  `INT`, an integer into a `BOOL`, `TRUE` unless it is 0, or into an enumeration, a number of
  milliseconds into a `TIME`;
- an integer as a condition, true unless it is 0; arithmetic on bit strings, `AND` and `NOT` on
  numbers, `MOD` on a `REAL`; `=` and `<>` on whole arrays, structures and function blocks; two
  equal labels in a `CASE`, where the first one counts;
- the variables of a function block from outside it (`pump.speedSet`), to read and to write; methods
  that say neither `PUBLIC` nor `PRIVATE`, as public ones; a method of a function block that
  overrides another without `OVERRIDE`;
- global variables without `VAR_EXTERNAL`; functions that call themselves, 64 calls deep; a function
  block as a variable of a function, new at each call; arguments by order and by name in one call;
  a `VAR_IN_OUT` given a number of another type, copied in and back;
- `POINTER TO`, `ADR`, `REF=`, `SIZEOF` and `__ISVALIDREF`.

A function of one's own has no types such as `ANY_NUM`: the standard keeps those for its own
functions. `tests/standard` of `plc-emu-st` shows each part of the languages by small programs with
their results, and what is refused.

**The emulator's functions.**

| Function | What it gives |
| --- | --- |
| `EMU_DT()` | The seconds since the program's previous scan |
| `EMU_TIME()` | The time since the emulator started, a `TIME` |
| `EMU_UNIX()` | The seconds since 1970, by the device's clock |
| `EMU_RANDOM()` | A number from 0 up to 1 |
| `EMU_LOG(...)` | Writes its arguments to the event log |
| `EMU_IDLE()` | The seconds since a master last asked the device anything |

**Libraries.** `lib:control` (`resources/st/control.st`) has function blocks for the control of a process:
`RampLimiter`, `FirstOrderLag`, `Integrator`, `PiecewiseCurve`, `Hysteresis`, `BandTrip`, `Pid`,
`HeartbeatCounter`, `HeartbeatWatchdog`, `StartStopSequencer`. A site names it among its programs;
`plc-emu libraries control` prints it.

```
level : Pid;            (* brings the tank's level to its setpoint with the pump's speed *)
charge : Integrator;    (* kWh in a battery, from the kW that flow in and out *)
heater : Hysteresis;    (* on at 18 degrees, off at 22 *)

level(SP := levelSet, PV := tankLevel, KP := 4.0, TI := 30.0, MANUAL := NOT running);
charge(IN := power, GAIN := 1.0 / 3600.0, LOW := 0.0, HIGH := capacity, INITIAL := capacity / 2.0);
heater(IN := temperature, ON_AT := 18.0, OFF_AT := 22.0);
```

## Vendors

A vendor is how a family of controllers behaves on the wire, whatever its program does. The
built-in ones answer to their maker's name too (`schneider`, `rockwell`, `ge`, `siemens`,
`beckhoff`, `advantech`); a site may name a file of its own, and `overrides` changes any key of one.

Sites written before 0.11.1, when vendors were personalities, load as they are, with a note:
a device's `personality`, now deprecated, is read as its `vendor` when it has none, and a file
under a folder `vendors` or `personalities` is looked for under `vendors` first, then under
`personalities`. `plc-emu personalities` lists the vendors too.

| Vendor | Words | Memory | Requests served | Connections |
| --- | --- | --- | --- | --- |
| `generic` | ABCD | what the map names, nothing else | at once | no limit |
| `schneider-modicon` | CDAB | %MW, read alike by functions 3 and 4 | at the end of a MAST cycle, 8 a cycle | 32 |
| `rockwell-logix` | CDAB | the arrays of the Modbus server instruction | when its task runs | 4 |
| `ge-fanuc` | CDAB | %R (1024 by default), %AI, %Q, %I | in the communications window of the sweep | 16 |
| `siemens-s7` | ABCD | the data block of MB_SERVER | when the program calls MB_SERVER | 1 an instance |
| `beckhoff-twincat` | CDAB | %MW from register 12288 (0x3000) | at once, beside the runtime | 8 |
| `advantech-adam` | CDAB | %MW from 42001, its bits from 02001, the I/O modules from 40001 and 00001 | at once, beside the program | 4 |
| `codesys` | CDAB | inputs (%IW) and outputs (%QW) of the server device | at the end of the bus cycle | 8 |
| `openplc` | ABCD | %QW from 0, %MW from 1024, %MD from 2048, %ML from 4096 | at once | no limit |

The processors, whose times make a scan as long as on the real thing (see [Timing](#timing-and-the-probe)).
\* is assumed, the rest is from the maker's data sheet or manual:

| Vendor | Processor | Bit | Word | Float | Overhead | Task |
| --- | --- | --- | --- | --- | --- | --- |
| `schneider-modicon` | BMX P34 2020 | 0.123 µs | 0.217 µs | 1 µs\* | 0.7 ms | MAST, periodic, 50 ms |
| `siemens-s7` | CPU 1214C | 0.08 µs | 1.7 µs | 2.3 µs | 0.5 ms\* | OB1, cyclic |
| `ge-fanuc` | IC695CPE305 | 0.072 µs | 0.15 µs\* | 0.3 µs\* | 1 ms\* | normal sweep, cyclic |
| `advantech-adam` | 80188-40 | 1.6 µs\* | 1.6 µs\* | 20 µs\* | 3.7 ms | periodic, 50 ms\* |

The others give no times: Rockwell gives one for each instruction on each controller, not one a
kind; Beckhoff, CODESYS and OpenPLC run on processors of every size. Their scans take what they take
the emulator until `[hardware]` gives times, from a data sheet or measured.

**What is documented and what is assumed.** Each vendor file lists in `references` the
documents its values come from, and marks with `# assumed` the values no document gives:

- Schneider Electric: requests served each MAST cycle (8 for a BMX P34 20, 32 for an M580
  BMEP584040), from FAQ000271408 and the Modicon platform catalogue;
- GE: the Modbus/TCP server of PACSystems (16 server connections, no inactivity timeout, the
  functions, exception 2 past the configured memory) from GFK-2224, the communications window of
  the sweep from GFK-2222;
- Siemens: MB_SERVER called by the cyclic program, one instance a connection, from the Siemens
  Industry Online Support entry 102020340;
- Beckhoff: the memory areas of the TF6250 default configuration;
- Advantech: the addresses of the program's memory and of the I/O modules, the 4 connections and the
  time of a scan (4.1 ms with the first KB of program, 0.4 ms more with each other one), from the
  manual of the ADAM-5510KW series; the functions, from the manual of the ADAM-5000/TCP, which takes
  the same modules;
- OpenPLC: its documented Modbus addressing;
- the processors: the data sheets of the BMX P34 2020 (8.1 Kinst/ms of Boolean instructions, 6.4
  Kinst/ms of 65 % Boolean and 35 % fixed arithmetic, a system overhead of 0.7 ms a MAST cycle), of
  the CPU 1214C (bit 0.08 µs, word 1.7 µs, floating point 2.3 µs) and of the IC695CPE305 (0.072
  ms per 1000 Boolean instructions).

How long an answer takes, its jitter and how much longer a scan may run are not in any manual:
they are assumptions until measured with `plc-emu probe`. `plc-emu vendor NAME` prints a
vendor with its references.

## Timing and the probe

A vendor's `[timing]` says when and how fast a device answers:

```toml
[timing]
delay = "2ms"            # every answer waits this long,
jitter = "3ms"           # and up to this much more
answer = "end-of-scan"   # or "immediate": requests wait for the running scan to end
per_scan = 8             # with end-of-scan: requests served a scan, over all connections; 0: all
scan_jitter = "2ms"      # a scan takes up to this much longer than its interval

[clock]                  # the controller's own clock, which stamps what it measures
offset = 0.0             # seconds ahead of the host's clock
drift_ppm = 0.0          # how fast it runs away

[hardware]               # what the device is, and how fast its processor is
description = "BMX P34 2020: a processor module of the Modicon M340 range"
cpu = "BMX P34 2020"
bit = "0.123us"          # one instruction on bits: a contact, a coil, a logic operation
word = "0.217us"         # on words: a move, a comparison, integer arithmetic, a call
float = "1us"            # in floating point
overhead = "0.7ms"       # what the system takes of each scan besides the program
```

**How long a scan takes.** A program that takes a controller 3 ms takes the emulator a few
microseconds. With `[hardware]`, the emulator counts the instructions of each scan as a data sheet
counts them, on bits, on words and in floating point (each load, store, operation, call, jump and
step of a loop), and the scan ends when it would on the hardware, after
`overhead + bits × bit + words × word + floats × float`: the emulator sleeps what the hardware takes
beyond its own time. The requests that wait for the end of the scan (`answer = "end-of-scan"`) are
served then, the next scan starts no sooner, and a scan longer than its period pushes the next one,
as an overrun does. A cyclic task (`scan = 0`: Siemens OB1, a GE normal sweep, a Logix continuous
task) starts the next scan as soon as the last one ends: on the emulator, no sooner than a
millisecond after it started. `GET /api/devices/{name}` shows the last scan's instructions and its
time on the hardware (`hardware_scan_us`) beside the emulator's (`last_scan_us`).

A standard function counts as one instruction and a standard function block as a few: a `SQRT` or
a `TON` takes a real processor longer than an addition. Without processor times, measure: a
counter the program increments each scan, watched with `plc-emu probe --watch`, gives the scan.

What a manual does not say can be seen from outside. `plc-emu probe` asks a real controller with
reads only, functions 1, 2, 3, 4, 17 and 43, and never a function that writes: what it answers,
how much a request may ask, what is past its memory, how long an answer takes, whether answers
wait for the end of the scan and how often a value changes. With `--draft` it writes a
vendor that behaves as it saw:

```bash
plc-emu probe 192.168.1.10 --unit 1 --register 100 --watch 200 --draft my-plc.toml
```

`--connections N` opens N connections at once to find the limit; on a controller in service that
may lock another master out for a moment, so it is off unless asked.

## Real time

The scans of a site run on one thread, against absolute moments: a scan that starts late does not
move the next one, and a site does not drift from the clock. How late a scan starts is up to the
host. `GET /api/devices` shows it for each device: `late_us` for the last scan, `max_late_us`,
`mean_late_us`, and `overruns`, the scans that started so late that a whole cycle was left out.
`GET /api/health` shows the same for the world.

On a busy host an ordinary thread waits its turn. `plc-emu run` can set the thread that scans
for real time (Linux):

| Option | What it does |
| --- | --- |
| `--cpu N` | Runs the thread on CPU N alone |
| `--priority N` | Gives it the real-time policy `SCHED_FIFO` at priority N, 1 to 99: it runs before every ordinary thread as soon as it wakes. Needs `CAP_SYS_NICE` or a real-time priority limit as high (`ulimit -r 99`) |
| `--spin DURATION` | Stops sleeping this long before each scan, such as `100us`, and spins until the scan is due: the scan starts within microseconds of it, whatever the kernel takes to wake a thread. A CPU stays busy for that long every scan |
| `--lock-memory` | Keeps the process's memory in RAM. Needs no limit on locked memory (`ulimit -l unlimited`) or `CAP_IPC_LOCK` |

The emulator stops with an error when a setting cannot be made. It never runs without one that
was asked for. In a container, the same settings take limits, and no other privilege:

```bash
docker run --ulimit rtprio=99 --ulimit memlock=-1 --cpuset-cpus 2,3 IMAGE \
  run /app/site.toml --cpu 3 --priority 80 --spin 100us --lock-memory
```

```yaml
services:
  plc:
    image: IMAGE
    command: ["run", "/app/site.toml", "--cpu", "3", "--priority", "80", "--spin", "100us", "--lock-memory"]
    cpuset: "2,3"
    ulimits:
      rtprio: 99
      memlock: -1
```

The table shows how late a 1 ms scan started over 20 s on a desktop with 16 CPUs and a stock
Ubuntu kernel (`PREEMPT_DYNAMIC`). The loaded runs had 32 processes spinning on the CPUs:

| Settings | Idle: mean, worst | 32 busy: mean, worst | Cycles left out, busy |
| --- | --- | --- | --- |
| none | 56 us, 5.7 ms | 123 us, 17.7 ms | 472 of 21 000 |
| `--cpu` | 69 us, 4.1 ms | 94 us, 28.8 ms | 233 |
| `--spin 200us` | 0 us, 3.0 ms | 355 us, 22.0 ms | 1 879 |
| `--cpu --priority 80` | 5 us, 3.0 ms | 6 us, 4.6 ms | 4 |
| `--cpu --priority 80 --lock-memory` | 5 us, 91 us | 7 us, 3.6 ms | 6 |
| `--cpu --priority 80 --spin 100us` | 0 us, 20 us | 0 us, 152 us | 0 |

Pinning and spinning without a real-time priority help an idle host, and make a busy one worse:
the thread is held to a busy CPU, or uses up its turn spinning. With the priority, the worst case
falls from tens of milliseconds to a few. With the spin as well, the mean falls to nothing and the
worst case usually to hundreds of microseconds. The worst case varies from run to run, as it does
on any kernel that is not a real-time one: the last row, run again on Alpine (musl) with
`--lock-memory` added, had a worst of 2.1 ms and 4 cycles left out.

**Is it hard real time?** No. Hard real time means a bound that holds on every scan, and that is
the kernel's to give, not a program's. It takes a `PREEMPT_RT` kernel and CPUs that the kernel
keeps for the emulator (`isolcpus`, `nohz_full`, `rcu_nocbs`, interrupts moved elsewhere with
`irqaffinity`). A container shares the host's kernel, so it can be no more real-time than the
host. Even then, part of the emulator is not real-time:

- the REST API locks the runtime while it lists devices or variables, or pokes one, and a scan
  that is due meanwhile waits;
- programs allocate memory as they run;
- each Modbus request locks the memory of its device, briefly.

The settings above make the emulator start a scan within microseconds of its moment. On a busy
host they keep the worst case at a few milliseconds or below, instead of tens. That is enough to
test a master's timing against a controller.

The scans of every device of a site, and of its world, run one after another on the one thread,
in the same order every time. That keeps the values that devices read of each other consistent,
and a scenario in simulated time identical from run to run. A site whose scans take longer in
total than its shortest cycle shows overruns. Devices that have nothing to do with each other go
into sites of their own, each in its own process. Those that read each other's values stay in one
site, which runs [in parts](#a-site-in-parts).

## A site in parts

A site can run in several processes, on one host or on more, each with some of its devices. The
site file, the maps and the programs stay as they are: the command line says which process runs
what. Without these options one process runs the whole site, which is the fastest way as long as
its scans fit into its shortest cycle: the devices of one process share its memory, and those of
two hear of each other over a link.

On one host, one process starts the others itself:

```bash
plc-emu run site.toml --split pump,vent            # the pumps and the ventilation in one of their own
plc-emu run site.toml --split pump --split vent    # each in one of its own
```

The process that is started, the main part, runs the world and the devices that no `--split`
names. Each process has a thread of its own that scans, and whoever uses the site sees one:

- Every device answers where the site puts it, on the network or on a serial line. The REST API
  at the site's address answers for all of them, `GET /api/events` has what happened to each, and
  a `retain` file keeps the values of all.
- Nothing of the main part scans or answers until the others are there. It stops them with
  itself, on Ctrl-C or on `SIGTERM`, and they stop as well when it is killed.
- A part that ends on its way is started again after a second. Its devices were off for that
  long, and start from what they keep.
- `--cpu N` is the CPU of the main part's scans, and the next ones are those of the others. The
  other settings for [real time](#real-time) are the same for all.

On several hosts, or to start each part by itself:

```bash
plc-emu run site.toml --only station,flowmeter,vent --link 0.0.0.0:7084       # the main part
plc-emu run site.toml --only pump --join 10.0.0.1:7084 --http 0.0.0.0:8081    # another one
```

| Option | What it does |
| --- | --- |
| `--split DEVICE,...` | Starts a process for these devices, and runs the rest. Once more for each further process |
| `--only DEVICE,...` | Runs these devices and no other |
| `--link ADDRESS` | With `--only`: makes this the main part, which runs the world, and which the others join here |
| `--join ADDRESS` | With `--only`: joins the main part at this address. There can be several such parts |

The name of a replicated device stands for all its copies, `pump-2` for one of them.

Every part reads the same site file. It holds the values of the devices of the others too, and the
world's global variables, so a program reads `PUMP_1.speed` as if the pump ran beside it. What a
scan changed is in the next part within 5 ms, most of it at once, and what a master or the REST API
changed within 10 ms, and the time the network takes; between two parts that joined it goes through
the main one, and takes twice that. However the parts are started:

- Each scans on a clock of its own. A change from another part may come after the scan of one
  device and before that of the next: they act on it a scan apart, as devices on a network do,
  and not in the same cycle as in one process. One that is taken back within 10 ms may pass
  unseen.
- A value that two parts change at the same moment is, of a device, what the part that runs the
  device made it, and of the world, what the main part did.
- The parts run the same version of the emulator, from the same files. One that does not fit is
  turned away, and both log why.
- The devices of one [serial port](#serial-lines), or of one pseudo-terminal, run in one part: a
  host opens a port once.
- Scenario tests run the site in one process.

Of parts that are started by themselves:

- One that joins waits for the main one, and starts with the values it has. Either may stop and
  come back at any time. Meanwhile the values of its devices stay as they were.
  `GET /api/events` says who joined and who went.
- The main part's REST API asks that of another part, if it has one it can reach: give each its
  own address with `--http`. Where it cannot, `GET /api/devices` says `"here": false`: the
  device's values can be read and set all the same, and the rest is answered with 409.
- The file of `retain` is the main part's.
- The link has no password: keep it on a network you trust.

```yaml
services:
  site:
    image: IMAGE
    command: ["run", "/app/site.toml", "--split", "pump"]
```

## Scenario tests

A scenario starts its site on free ports and runs steps that write, wait and check through Modbus:

```toml
[scenario]
name = "speed limit"
site = "../site.toml"            # relative to this file
device = "plc"                   # the device of the steps that do not name one
time = "simulated"               # the steps move the site's time; "real", the default: the host's
timeout = "1s"                   # how long an answer may take; 5 s when left out

[[step]]
name = "a limit is taken and held"
write = { speedLimit = 80.0 }    # through Modbus, encoded as the map says
within = "10s"                   # the expectations may take this long to hold
expect = ["speed <= 80 ± 1", "status == 3", "40120 > 0"]

[[step]]
name = "a limit out of range is refused"
write = { speedLimit = -5.0 }
refused = "illegal-value"        # the write must get this exception

[[step]]
world = { "Tank.inflow" = 12.5 } # a variable of the world's programs
poke = { "Main.mode" = 2 }       # a variable of the device's programs
set = { level = 10.0 }           # a value of the device, as its program would set it
wait = "2s"
expect = ["var:Main.state == 4", "world:Tank.inflow == 12.5"]

[[step]]
name = "off the network for a minute"
comm = { mode = "silent", seconds = "1m" }  # as POST /api/devices/{name}/comm takes it
write = { speedLimit = 50.0 }
refused = "no-answer"            # the write gets no answer
expect = ["speed == no-answer", "var:Main.limit == 80"]
```

**ASSERT.** A step in which an `ASSERT` of a program fails fails too, with where the `ASSERT` is
and what it found: `ASSERT(level <= levelHigh)` is a check that must hold while the scenario runs.
So a test of a library is a program that calls its blocks and checks them with `ASSERT`, run by a
device of a small site, and a scenario of steps that only `wait`. Outside a test a failed `ASSERT`
goes to the event log the first time it fails, and the program goes on.

An expectation is `NAME OP VALUE`, `OP` one of `==`, `!=`, `<`, `<=`, `>`, `>=`, with `± TOLERANCE`
(or `+- TOLERANCE`) after the value. `NAME` is a value of the device's maps, read through Modbus,
an element of an array with its indices (`arr[3]`; as a key of `write` or `set` in quotes,
`"arr[3]" = 3.3`); a raw address such as `40120`, the register as it goes on the wire;
`var:PATH`, a variable of the device's programs; or `world:PATH`, one of the world's. Text compares with `==` or `!=` to text in
quotes, `serial == 'PS-0001'`, and `write` and `set` give a string text. The values of a step's
`write` go out in the order of their names.

**Refusals and communication faults.** `refused` says how the device must turn the writes of its
step down: `illegal-function`, `illegal-address`, `illegal-value`, `device-failure`, `busy`,
`gateway-path-unavailable`, `gateway-target-failed`, the number of another exception, or
`no-answer`, when no answer may come within the scenario's `timeout`. An expectation takes the
same names after `==` where a read must be turned down: `40120 == illegal-address`,
`speed == no-answer`. `comm` disturbs the device's communication before the rest of its step, as
the REST API does: `silent` (no answer, and what is written does not reach the device),
`exception` with a `code`, `slow` with a `delay`, or `normal`, and with `seconds` for so long of
the site's time. The example's `link.toml` takes the station off the network until its watchdog
stops the pumps. In simulated time `slow` changes nothing, and each request to a silent device
takes the `timeout` of the host's time: a short one keeps the scenario quick.

**Real and simulated time.** In real time, the default, a scenario runs its site as `plc-emu run`
does: `wait = "2s"` takes two seconds, and a host too busy to scan on time can fail a step. With
`time = "simulated"` nothing scans by itself: `wait` and `within` move the site's time, every scan
runs at its own moment of it, and the scenario takes as long as the host needs to compute it, the
same way every run. The example's `watchdog.toml` goes through half a minute of the station in
well under a second. What belongs to the host's time is left out: a device answers at once,
whatever the `delay`, `jitter` and `answer` of its vendor, `time_scale` says nothing, and a
site without a `seed` takes 1. So test the logic of the programs in simulated time, and how a
device answers in real time. `plc-emu test --time simulated` (or `--time real`) runs every
scenario so, whatever it says.

**A report.** `plc-emu test --report FILE` writes how it went to a file as well, as JSON, for
whatever reads the tests of a build. `passed` and `failed` count the steps; a scenario that did
not start has an `error` in place of its steps and counts as one that failed.

```json
{
  "failed": 1,
  "passed": 1,
  "scenarios": [
    {
      "file": "tests/limit.toml",
      "name": "speed limit",
      "notes": [],
      "seconds": 0.215,
      "steps": [
        { "failures": [], "name": "a limit is taken and held", "passed": true, "seconds": 0.211 },
        {
          "failures": ["write speedLimit = -5: taken, but it should be refused with illegal-value"],
          "name": "a limit out of range is refused",
          "passed": false,
          "seconds": 0.004
        }
      ]
    }
  ],
  "seconds": 0.215
}
```

## REST API

`GET /api/openapi.json` describes the API as OpenAPI 3.1. A browser shows that description at
`/doc` with Swagger UI, where a request can be filled in and sent to the site, and at `/redoc`
with ReDoc; both pages load what shows it from a CDN. The description is generated from the
handlers, with the same list of routes the server uses, so the two cannot differ. Paths,
parameters and request bodies are exact; responses are described, with examples.

| Method and path | What it does |
| --- | --- |
| `GET /api/health` | The site's name, uptime and devices |
| `GET /api/devices` | Every device: address, serial line, vendor, scan, state, counters, the time of its last scan on the emulator and on the hardware, how late its scans start (`late_us`, `max_late_us`, `mean_late_us`, `overruns`), and `here`, false when only its values are known: it runs in a [part of the site](#a-site-in-parts) that cannot be asked |
| `GET /api/devices/{name}` | One device, with its programs, the notes on its maps, its timing, clock and hardware, and the instructions of its last scan |
| `GET /api/devices/{name}/points` | The values of its maps, in engineering units; a string's, its text; an array's, each element as `name[3]` |
| `PUT /api/devices/{name}/points/{point}` | `{"value": 12.5}`, or a string's `{"value": "text"}`, sets a value as its program would; `{"force": 12.5}` forces it, `{"force": null}` releases it |
| `GET /api/devices/{name}/variables?filter=x` | Its programs' variables |
| `PUT /api/devices/{name}/variables` | `{"path": "Main.mode", "value": 2}` |
| `POST /api/devices/{name}/comm` | `{"mode": "silent" \| "exception" \| "slow" \| "normal", "code": 6, "delay": 0.5, "seconds": 10}`; `delay` and `seconds` in seconds, or as `"500ms"` |
| `POST /api/devices/{name}/stop`, `/run`, `/restart`, `/reset`, `/reload` | Stop its programs; run them; a warm restart, in which the `RETAIN` variables and the device's memory keep their values; a cold restart, from the initial values; read their files again, keeping what is still `RETAIN` |
| `GET /api/world/variables?filter=x`, `PUT /api/world/variables` | The world's variables |
| `GET /api/events?since=0&limit=100` | What happened: writes, faults, program logs, connections |

## The example

`examples/pumping` is a pump station that fills a water tank:

| Device | Vendor | Address | What it is |
| --- | --- | --- | --- |
| `station` | `schneider-modicon` | `127.0.0.1:5020`, unit 1 | The station controller, in Structured Text: start and stop, flow or level control, dry-run protection, emergency stop, a watchdog on the master's heartbeat, duty and standby of the pumps |
| `flowmeter` | `generic`, strict unit id | `127.0.0.1:5021`, unit 1 | A flow meter, input registers only |
| `pump-1`, `pump-2` | `generic` | `127.0.0.1:5022`, units 11 and 12 | The pumps' drives, one program for both, each with a strict interface of its own |
| `vent` | `ge-fanuc` | `127.0.0.1:5023`, unit 1 | The pump house ventilation, in ladder logic (PLCopen XML) |

The world (`world/process.st`) fills and drains the tank and warms the pump house. Its tests
(`examples/pumping/tests`) show each part at work: `make scenarios` runs them.

## Development

```bash
make help        # the targets
make build       # every crate, with the tests
make test        # every test, the end-to-end ones too, and the scenarios of the examples
make test-e2e    # the end-to-end tests alone: modbusctl, a Modbus master, asks a running site
make clippy      # warnings are errors
make fmt         # rustfmt.toml has options of nightly rustfmt only
```

The toolchain is pinned in `rust-toolchain.toml`; formatting needs a nightly rustfmt. Once per
clone, `make pre-commit-install` installs the hooks of `.pre-commit-config.yaml`.

| Crate | What it is |
| --- | --- |
| `plc-emu-core` | Memory, register maps, the codec, vendors, the device |
| `plc-emu-st` | Structured Text: the parser and the interpreter; Instruction List to Structured Text and back; the `Visitor` of the syntax tree, for conversions of one's own |
| `plc-emu-plcopen` | PLCopen XML (ladder, FBD, SFC, IL, ST) to Structured Text |
| `plc-emu-modbus` | What a device answers to a Modbus request, over TCP and RTU alike |
| `plc-emu-modbus-tcp` | The Modbus TCP server and the probe |
| `plc-emu-modbus-rtu` | Modbus RTU: what a serial line carries |
| `plc-emu-serial` | Serial ports and pseudo-terminals, on serial2 or on tokio-serial |
| `plc-emu-rt` | The real-time settings of the thread that scans |
| `plc-emu` | Sites, the runtime, scenario tests, the REST API and the command line |
| `plc-emu-tests` | What the tests of the emulator as a whole share: their site, and a site run in a process of its own |
| `plc-emu-tests-smoke` | Smoke tests: the program says what it is, checks a site, runs one and stops |
| `plc-emu-tests-integration` | Integration tests: one site asked by Modbus TCP, by Modbus RTU and by its REST API |
| `plc-emu-tests-e2e` | End-to-end tests: `modbusctl` asks a site that the program runs |

Only `plc-emu-rt` and `plc-emu-serial` have unsafe code, the calls to the C library.

`make test` runs every test: the unit tests, the doc tests and the scenarios of the examples, and
the smoke, the integration and the end-to-end tests, which `make test-smoke`,
`make test-integration` and `make test-e2e` run alone. The end-to-end tests ask the emulator with
[modbusctl](https://github.com/otfabric/modbusctl), a Modbus master in Go that shares no code with
it. It is the git submodule `deps/otfabric/modbusctl`, at a release, and `make` builds it before it
runs them (`scripts/build-modbusctl.sh`): with the Go of the host, or with the Go of the
distribution, which it installs with apt-get or dnf where there is none, or else in a container,
with podman or docker. `MODBUSCTL=/a/path/to/modbusctl` runs them with another one.
`cargo test --workspace` leaves them out, and needs nothing but Rust. A test of the repository as
a whole is in `tests`.

The dependencies: tokio, tokio-modbus, serial2, serial2-tokio, axum, clap, serde, serde_json, toml,
thiserror, anyhow, tracing, tracing-subscriber, roxmltree, libc, utoipa and utoipa-axum.

With the feature `tokio-serial` the serial ports are on the crate tokio-serial, in place of serial2:
`cargo build --release -p plc-emu --features tokio-serial`. It brings serialport, under the MPL-2.0,
which is why it is off unless asked for. The lines behave the same.

A project that keeps its own sites in a repository of its own can ship the emulator under its own
name. It needs a binary crate with `plc-emu` as a dependency (by path, or git) whose `main` runs
the command line, unchanged:

```rust
fn main() -> std::process::ExitCode {
    plc_emu::cli::main_as(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}
```

Its `--version` gives its own version and the engine's, such as `0.1.0 (plc-emu 0.2.0)`.

See [CONTRIBUTING.md](CONTRIBUTING.md) for how to change it and [CHANGELOG.md](CHANGELOG.md) for
what changed.

## License

[Apache-2.0](LICENSE).
