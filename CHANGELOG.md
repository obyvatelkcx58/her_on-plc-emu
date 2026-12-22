# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.16.1] - 2026-12-22

### Changed

- Bumped rust toolchain version from 1.93.1 to latest stable version which is available at the time 1.100.1

## [0.16.0] - 2026-12-22

### Added

- Swagger UI at `/doc` of the REST API: it shows the description of the API, and sends the requests one fills in to the site.

### Changed

- Refactor: big files, types, modules splitted into separate modules/files.
- ReDoc is at `/redoc` of the REST API. `/api/docs`, where it was before, leads there. `/api/openapi.json` is where it was.

## [0.15.0] - 2026-12-21

### Added

- An image of `plc-emu`, on Alpine. `make docker-build` builds it, and `make docker-run` runs a site in it, the example or the one of `SITE=`, with Docker or Podman and the compose that is there. See "Quick start" in the README.

### Changed

- The git submodules are both under `deps/`: the scripts that the Makefile runs as `deps/her_on-rust-scripts`, before `her_on-scripts-dev-rust-env-setup`, and `modbusctl` as `deps/otfabric/modbusctl`, before `deps/modbusctl`. A clone of before gets them there with `git submodule update --init --recursive`; its old folders stay behind, to be deleted.

## [0.14.0] - 2026-12-20

### Added

- Tests of the emulator as a whole, in crates of their own: smoke tests of the program (`plc-emu-tests-smoke`), integration tests that ask one site by Modbus TCP, by Modbus RTU and by the REST API (`plc-emu-tests-integration`), and end-to-end tests in which `modbusctl`, a Modbus master that shares no code with the emulator, asks a site that the program runs (`plc-emu-tests-e2e`). `make test-e2e` builds `modbusctl` from the submodule `deps/modbusctl` and runs the last ones. See "Development" in the README.

## [0.13.1] - 2026-12-17

### Changed

- The parts of a site tell each other what a scan changed as soon as it ends, and any other change within 10 ms. Before, they did so every 20 ms, so that a device could act on the values of one in another part a scan or more too late. The link compares only the devices in which something has changed, so it takes no more of the processor than before, but on a site where something scans all the time. See "A site in parts" in the README.

### Fixed

- `plc-emu convert`: the Instruction List of a `FOR` ends as the `FOR` does when its end is a variable that holds the greatest value of its type, and when its counter has a subrange, `hour : INT (0..23)`, or a named type. Before, the Instruction List went on for ever, or stopped the device with a value outside the subrange.
- `make git-submodules-update` runs the script of this repository's submodule. Before, it named one that is not there. `make clippy` lints every target, and the feature `tokio-serial`, again: a second `clippy` further down the Makefile had taken its place.

## [0.13.0] - 2026-12-17

Structured Text, Instruction List and the textual charts follow IEC 61131-3 in full. Programs that the standard refuses, and that ran before, may now be refused when they are read: run `plc-emu check` on a site before the update. What still runs beyond the standard is listed in "Beyond the standard" in the README.

### Added

- Several resources in a `CONFIGURATION`, each with global variables, tasks and programs of its own. Where two of them have something of one name, it is `Left.level` and `Right.level` to the site, the REST API and the tests. Resources of PLCopen XML are converted the same way. See "Tasks" in the README.
- A task of its own for an instance of a function block: `PROGRAM main WITH Slow : Main(counter WITH Fast)`.
- `STRUCT OVERLAP`, whose members share their bytes. Members of a structure declared `AT %I*`, whose addresses `VAR_CONFIG` gives.
- `VAR_ACCESS` in a program, `VAR_EXTERNAL` in a resource, `PROGRAM RETAIN`, and `INTERNAL` functions and types of a namespace.
- The characters of a string, `s[1]` being the first.
- `CASE` on values of any elementary type, with ranges: `T#0s..T#1m`, `'a'..'m'`.
- One name in several enumerations, named with its type where it is not clear: `Mode#Idle`, `Light#Idle`.
- Direct addresses of several numbers, `%IW2.5.7`. The key `levels` of `[iec]` in a vendor file says what each number counts.
- In Instruction List: calls of methods and of functions in a namespace, `ST?`, and the transitions and the actions of a chart. `plc-emu convert` writes them.
- The `Visitor` of the syntax tree is public: a conversion of Structured Text to another language is a `Visitor` of one's own, as in `tests/visitor.rs` of `plc-emu-st`.
- `tests/standard` of `plc-emu-st`: a small program for each part of the languages, with its results and with what is refused, run as Structured Text and as Instruction List.

### Changed

- **Breaking change**: types are checked when the programs are read: those of operators, conditions, `CASE`, `FOR`, indexes, arguments and assignments. An error names the types as the program does: `LIGHT does not go into MODE`. Before, `level + 'x'` stopped the device when the program got there, and a value of one enumeration went into another.
- **Breaking change**: a call gives every `VAR_IN_OUT`, and a call without names every input: `timer(TRUE)` is an error, `timer(IN := TRUE)` is not. Before, what was left out kept its value.
- **Breaking change**: `REAL_TO_DWORD`, `LREAL_TO_LWORD` and the way back copy the bits, as the standard has it. Before, they converted the number.
- **Breaking change**: a conversion to an integer rounds a half to the even number: 2.5 to 2, 3.5 to 4. Before, it went away from 0. `WORD_TO_BOOL` takes the lowest bit. Before, it was true unless the word was 0.
- **Breaking change**: a result of `REAL` values is a `REAL`, and its text is the shortest one that reads back, `0.1`. Before, it was worked out as an `LREAL`, so that `r1 + r2 = r3` could be false where it is true on a controller, and the text was `0.10000000149011612`.
- **Breaking change**: the sign and `NOT` bind before `**`: `-2.0 ** 2` is 4. Before, it was -4.
- **Breaking change**: a variable of a subrange starts at its lowest value, and a value outside the subrange is an error. Before, it started at 0 and took any value.
- **Breaking change**: a method of a class that overrides another says `OVERRIDE`, and one of a function block may. Both have the access of the one they override. What is `PRIVATE` is not inherited, so a block that extends another may have a variable or a method of that name. A method does not reach the `VAR_TEMP` and the `VAR_IN_OUT` of its function block.
- **Breaking change**: these are errors now: `EXIT` and `CONTINUE` outside a loop, the value of a function that has no result, a typed literal that its type does not hold (`INT#32768`), a parameter given twice, a `VAR_EXTERNAL` of another type than its global variable, a write to a `VAR_EXTERNAL CONSTANT`, a name that two `USING` bring in, a task or a program declared twice, `VAR_INPUT` in a class, `RETAIN` in a function, members of a structure that share bytes without `OVERLAP`, and two instructions of IL in one line.
- The compiler and the writer of Instruction List, now `il_writer.rs`, go through the syntax tree as a `Visitor`.
- Dates are worked out in a simpler way, with the same results.

### Fixed

- `plc-emu convert`: the Instruction List of a `FOR` up to the greatest value of its type, `FOR s := 120 TO 127` of a `SINT`, ends as the `FOR` does.
- `JMPCN`, `CALCN` and `RETCN` after a number. Before, they went on unless all its bits were 1.
- `T#1m30s-t` and `T#0s..T#1m` without spaces, comments inside comments of another kind, and parameters of a standard function that a call by name leaves out.
- Charts of PLCopen XML: a transition with an empty condition never fires, and a chart with a step that has a keyword for its name is left empty, each with a warning. Before, they kept the site from loading. A step may have any name that a variable may have, such as `Füllen`.
- PLCopen XML keeps `RETAIN`, `PERSISTENT` and `NON_RETAIN`, and an external variable has the initial value of its global one.

## [0.12.1] - 2026-12-17

### Changed

- Extracted `visitor.rs` file/module.

## [0.12.0] - 2026-12-17

### Added

- `plc-emu convert` writes a file of Structured Text in Instruction List: every body of a program, a function block, a function or a method, in its place, without the comments inside it. `--to il` takes PLCopen XML to IL through Structured Text. What IL has no instruction for stays Structured Text, with a warning. See "Instruction List" in the README.
- An IL body may begin with a function called with named parameters, `LIMIT(MN := 0, IN := x, MX := 9)`.

### Fixed

- Sites written before 0.11.1 load again, with a note: a device's `personality`, now deprecated, is read as its `vendor` when it has none, and a vendor file under a folder `vendors` or `personalities` is looked for under `vendors` first, then under `personalities`. `plc-emu personalities` lists the vendors too.

## [0.11.1] - 2026-12-17

### Changed

- **Breaking change**: Renamed `personalities` folder storing hw specs into `vendors`.

## [0.11.0] - 2026-12-17

### Added

- `ASSERT(condition)`, of the fourth edition of IEC 61131-3. A scenario step in which an `ASSERT` of a program fails fails too, with where the `ASSERT` is and what it found, so a program that checks a library's blocks with `ASSERT` is a test of the library. Outside a test a failed `ASSERT` goes to the event log the first time it fails, and the program goes on. See "Scenario tests" in the README.
- `MUTEX`, and the methods of `SEMA`, of the fourth edition: `LOCK`, `UNLOCK` and `TRYLOCK` of a mutex, which its owner may take again, `ACQUIRE`, `RELEASE` and `TRY_ACQUIRE` of a semaphore, and the functions `MUTEX_LOCK(m)`, `SEMA_RELEASE(s)` and the like. No task interrupts a program that holds a mutex. `LOCK` and `ACQUIRE`, which would wait, stop the program with an error instead. See "Tasks" in the README.
- Properties: `PROPERTY_GET` and `PROPERTY_SET`, read and written as a variable of their block, `tank.Level`.
- The UTF-8 strings of the fourth edition: `USTRING` and `UCHAR`, with their literals `U#'...'` and `USTRING#'...'`, and `LEN_CODE_UNIT`. Strings of a length, `STRING[20]`, and `LEN_MAX`.
- The bytes of a string and the string of bytes: `STRING_TO_ARRAY_OF_BYTE`, `WSTRING_TO_ARRAY_OF_BYTE`, `USTRING_TO_ARRAY_OF_BYTE` and `ARRAY_OF_BYTE_TO_STRING` and its kin.
- Sequential function charts written in a program file: `INITIAL_STEP`, `STEP`, `TRANSITION` with `PRIORITY`, and `ACTION`, with every qualifier, run as those of PLCopen XML are. See "Sequential function chart" in the README.
- Inputs of `R_EDGE` and `F_EDGE`. Before, the words were read and the input was its value.
- The typed counters and timers, `CTU_DINT`, `CTD_ULINT`, `CTUD_LINT`, `TON_LTIME` and the like, and the long names of the parameters of the standard blocks: `RESET`, `LOAD`, `SET1`, `RESET1`.
- The order of bytes, `TO_BIG_ENDIAN`, `FROM_BIG_ENDIAN`, `BIG_ENDIAN_TO_DINT` and the same of `LITTLE_ENDIAN`; `IS_VALID` and `IS_VALID_BCD`; the typed functions, `ADD_INT`, `LREAL_TRUNC_DINT`, `TRUNC_INT` and the like.
- Types that name values of an integer, `Colors : DWORD (Red := 16#FF0000)`; enumerations with an initial value, `Mode : (Off, Slow, Fast) := Slow`, or with the integer type of their values after them, `(Off, On) DINT`; and the initial value of a type, which its variables start with: `Level : INT := 5`.
- `NAMESPACE INTERNAL`, whose names are for the namespace around it alone; the address of a member in its structure, `AT %B2`, which is read and left out; `NOT Q => b`, an output's opposite; `[N(7)]` with a constant `N`.

### Changed

- **`LTIME`, `LTOD` and `LDT` count nanoseconds, as the standard has it.** Before, they were `TIME`, `TOD` and `DT`, to the millisecond. So `LTIME_TO_LINT` gives nanoseconds, `GET /api/devices/{name}/variables` shows an `LTIME` as `LT#5000000000ns`, and an `LTIME` at a direct address (`AT %ML0`) holds nanoseconds in its four registers.
- **`ULINT` and `LWORD` reach 2^64 - 1.** Before, a 64-bit value was computed with a sign. The REST API shows one above 2^63 as a number, and the `retain` file keeps it.
- A string keeps at most 32767 characters, and a `STRING[20]` 20. Before, it had no length.
- A variable of a type that has an initial value starts with it. Before, the type's initial value was left out.

## [0.10.0] - 2026-12-16

### Added

- Classes, interfaces and methods: a function block or a `CLASS` has `METHOD`s, `EXTENDS` another and `IMPLEMENTS` interfaces, and a method called through an interface, or on a block that others extend, is that of what the object is. A block runs its own body, and `SUPER()` the body of the one it extends. With `THIS^`, `SUPER^`, `ABSTRACT`, `FINAL`, `OVERRIDE`, and `PUBLIC`, `PROTECTED`, `PRIVATE` and `INTERNAL`, public when none is declared. See "Objects and references" in the README.
- `NAMESPACE`, and `USING` to bring its names in.
- References and pointers: `REF_TO` and `POINTER TO`, with `REF()`, `ADR()`, `^`, `REF=`, `?=`, `NULL`, `__ISVALIDREF` and `SIZEOF`. A pointer moves along its array with `+` and `-`. Following `NULL`, a variable of a call that has ended or a pointer past its array stops the program with an error. `GET /api/devices/{name}/variables` shows a reference as the name of what it refers to.
- Inputs and in-outs of `ARRAY[*]`, which take an array of any length, with `LOWER_BOUND` and `UPPER_BOUND`.
- The types `CHAR` and `WCHAR`, and the parts of an integer `w.%X3`, `w.%B1`, `w.%W0` and `w.%D0`, beside `w.3`.
- The standard function blocks `RTC` and `SEMA`.
- `VAR_CONFIG` gives a variable of a program its initial value, or its address where it is declared `AT %I*`, `AT %Q*` or `AT %M*`. `VAR_ACCESS` names a variable for the REST API and the scenario tests, `READ_ONLY` unless declared `READ_WRITE`. Before, both were read and did nothing.
- PLCopen XML: pointers, and the access paths and the `configVars` of a configuration. Before, a pointer was an error, and the access paths were left out with a warning.
- A device's program reaches a member of a structure or a function block of the world's by its name, `tank.level` or `beat.Q`, and writes it.

### Changed

- A program of a higher priority interrupts one of a lower priority between two of its statements: when the `SINGLE` variable of its task goes on, or when the moment of its interval comes, on the time the device's `[hardware]` gives its instructions. Before, a program always ran to its end, and a task due in the middle of a scan waited for the next one. See "Tasks" in the README.
- A `VAR_IN_OUT` is its argument itself, as the standard has it: what a block writes to it is in the argument at once, and `GET /api/devices/{name}/variables` shows the argument's value. Before, the block had a copy, which went back to the argument when the call ended.
- In the crate `plc-emu-st`, `Machine::global` takes the name of a member too (`TANK.LEVEL`) and gives where it is, which `load_global` and `store_global` take with its type.

### Fixed

- A device's program that writes a member of a structure of the world's, `shared.b := 7.5`, changes the world's variable. Before, the write was lost, and a read of the member worked only when the device declared the same types in the same order as the world.

## [0.9.2] - 2026-12-16

### Added

- The vendor `advantech-adam`: a controller of the Advantech ADAM-5510KW series, with the Modbus addresses, the connections and the scan time of its manual.
- `plc-emu run SITE --split DEVICE,...` runs a site in parts with one command: it starts a process of their own for these devices, starts it again should it end, and stops it with itself. See "A site in parts" in the README.
- A site in parts can have a `retain` file: the main part's, which keeps the values of all the devices.
- Serial port access abstraction (backend common trait). The feature `tokio-serial`: the serial ports are on the crate `tokio-serial`, as in 0.9.1. It brings `serialport`, under the MPL-2.0.

### Changed

- The serial ports are in the new crate `plc-emu-serial`, on the crate `serial2` in place of `tokio-serial`. Nothing under the MPL-2.0 is in the emulator any more, unless it is built with the feature `tokio-serial`.
- A serial port that cannot take the baud rate, the parity or the stop bits it is given is an error when the emulator starts. Before, the emulator started all the same.
- The REST API of the main part of a site answers for the whole site. In `GET /api/devices`, `here` is false only for a device in another part that cannot be asked; before, it was false for every device in another part.

### Fixed

- A forced value stays when a program writes the registers it lies in by their direct address, such as `%MW10`. Before, the program's value took its place.

## [0.9.1] - 2026-12-16

### Added

- Modbus RTU: a device with `serial = { port = "/dev/ttyUSB0" }` answers on a serial line, beside `listen` or in its place, as it does over TCP. Devices that name the same port share its line. The port `pty:PATH` is a pseudo-terminal, which a master on the same host opens at PATH: no hardware is needed. Scenario tests run over RTU too, on pseudo-terminals. See "Serial lines" in the README.
- `GET /api/devices` shows as `serial` the serial line a device is on.
- A site in parts: a site can run in several processes, on one host or on more, each with some of its devices. `plc-emu run SITE --only DEVICE,... --link ADDRESS` is the main part, which runs the world, and `--only DEVICE,... --join ADDRESS` another one. The devices still read each other's values and the world's variables by name, so the site, its maps and its programs need no change. Without these options one process runs the whole site, as before. See "A site in parts" in the README.
- `GET /api/devices` shows with `here` whether a device runs in the part of the site it asks.

### Changed

- The crate `plc-emu-modbus` keeps what a device answers, and its Modbus TCP server and the probe are in the new crate `plc-emu-modbus-tcp`. Modbus RTU is in the new crate `plc-emu-modbus-rtu`, on the `tokio-serial` crate.

### Fixed

- The emulator builds for 32-bit systems again, such as `armv7-unknown-linux-gnueabihf`.

## [0.9.0] - 2026-12-16

### Added

- Instruction List (IL), in program files and in PLCopen XML, converted to Structured Text: every operator of the standard with its modifiers, function blocks called with `CAL` or by an input, functions, labels and jumps. `plc-emu check` shows where a mistake is. Before, an IL body from PLCopen XML was left empty with a warning; now it runs.
- Sequential function charts: macro steps run the chart inside them, and actions, named transitions and conditions may be in IL. Before, a chart with any of these was left empty with a warning; now it runs.
- Ladder and function block diagrams: a jump goes to its label, forwards or backwards. Before, jumps were left out with a warning; now they count.
- `GET /api/devices/{name}` shows as `event` whether a program waits for the variable of its task, and `plc-emu check` says so.

### Changed

- A task's `SINGLE` variable counts: the task's programs run once each time the variable goes on, and no longer in every scan. With an `INTERVAL` too, they also run at that interval while the variable is off. The variable may be a global one, a value of the map, a bit or a direct address; `SINGLE := FALSE` is as none. Before, `SINGLE` was read and not used, and an event task of a PLCopen XML project ran in every scan, with a warning.

### Fixed

- A task keeps an `INTERVAL` that is no multiple of the device's scan: it runs at the scan nearest to each of its moments. Before, it ran too often: a task of 50 ms on a scan of 20 ms ran every 40 ms.

## [0.3.0] - 2026-12-15

### Added

- Simulated time for scenario tests: with `time = "simulated"` in `[scenario]`, or `plc-emu test --time simulated`, the steps move the site's time and every scan runs at its own moment of it. A scenario takes as long as its scans take to compute, and goes the same way every run. Most scenarios of the example run so: the tests of the examples take 3 seconds instead of 20.

- Arrays in register maps: `count` makes a point so many values of its type one after another, `stride` says how far apart they lie, and lists of both give more dimensions (`count = [4, 8]`). A master, a test and the REST API see each element as a value, a program sees an array. A bit field of an array is an array.
- Arrays at direct addresses: `log AT %MW200 : ARRAY[0..9] OF INT`, and arrays of `BOOL` at a bit address.
- The example's station controller shows the speed of each pump as an array.
- Communication faults in scenarios: `comm = { mode = "silent", seconds = "1m" }` in a step disturbs the device's communication as the REST API does.
- Scenarios check how a request is turned down: `refused = "no-answer"` for a write that must get no answer, and an expectation such as `40120 == illegal-address` or `speed == no-answer` for a read. `timeout` in `[scenario]` says how long an answer may take.
- `plc-emu test --report FILE` writes how the scenarios went as JSON: every scenario and every step, with what did not hold and how long it took.
- `POST /api/devices/{name}/comm` takes `delay` and `seconds` as text such as `"500ms"` too.
- The example's `link.toml`: a station off the network, whose watchdog stops the pumps.
- How late scans start: `GET /api/devices` shows `late_us`, `max_late_us`, `mean_late_us` and `overruns` (scans so late that a cycle was left out) for each device, and `GET /api/health` for the world.
- `plc-emu run --cpu N --priority N --spin DURATION --lock-memory` (Linux): the thread that scans runs on a CPU of its own, under the real-time policy `SCHED_FIFO`, spins the last moment before each scan, with the process's memory kept in RAM. A setting that cannot be made stops the emulator with what it needs. The README's "Real time" section shows what each setting gives, and how to set them in Docker.
- The crate `plc-emu-rt`: these settings, the only unsafe code of the emulator, on the `libc` crate.
- The REST API describes itself: `GET /api/openapi.json` gives OpenAPI 3.1, generated from the handlers with the routes themselves (crates `utoipa` and `utoipa-axum`), and `/api/docs` shows it with ReDoc.
- RETAIN: the variables of a `VAR RETAIN` or `VAR PERSISTENT` block keep their values through a warm restart, `POST /api/devices/{name}/restart`, and through `/reload` while the new programs still declare them retained. A cold restart, `/reset`, still gives every variable its initial value.
- Register maps: the types `int8` and `uint8`, a value in the low byte of a register, which a program sees as a `SINT` or a `USINT`.
- `lib:control` has `Pid`, a controller with limits of its output, no wind-up at them and a hand mode it leaves without a bump; `Integrator`, what a value a second adds up to, between two limits; and `Hysteresis`, a switch that goes on at one value and off at another.
- Values that outlive the emulator: with `retain = "state/retain.json"` in `[site]`, `plc-emu run` keeps the `RETAIN` and `PERSISTENT` variables of the programs and the values of the maps marked `retain = true` in that file, writes it when one has changed and when it stops, and starts from it the next time. Without the key every start is a cold one, as before.
- `plc-emu run` stops on `SIGTERM` as it does on Ctrl-C: `docker stop` no longer waits for its timeout.
- Structured Text: the types `DATE`, `TIME_OF_DAY` (`TOD`) and `DATE_AND_TIME` (`DT`) with their literals (`D#2026-12-16`, `TOD#14:30:00`, `DT#2026-12-16-14:30:00`), their arithmetic with `TIME`, their comparisons and conversions, and the functions `ADD_DT_TIME`, `SUB_DT_DT` and their kin, `CONCAT_DATE_TOD`, `CONCAT_DATE`, `CONCAT_TOD`, `CONCAT_DT`, `SPLIT_DATE`, `SPLIT_TOD`, `SPLIT_DT` and `DAY_OF_WEEK`. `TO_DT(EMU_UNIX())` is the device's clock. The REST API, a site's `params` and a scenario take and show them as text such as `"DT#2026-12-16-14:30:00"`.
- Sequential function charts (SFC) from PLCopen XML, converted to Structured Text: alternatives with their priorities, branches that run at once, jumps, named transitions, and actions with every qualifier of the standard. `Step.X` and `Step.T` are variables that programs, scenarios and the REST API read. Before, a chart was left empty with a warning; now it runs.
- Structured Text: `INSERT`, `DELETE` and `REPLACE` on strings; `BCD_TO_INT`, `INT_TO_BCD`, `WORD_BCD_TO_INT`, `INT_TO_BCD_WORD` and the like; and a value of an enumeration named with its type, `Mode#RUN`, which a variable of the same name does not hide.

### Changed

- A task's `PRIORITY` counts: of the programs due in the same scan, those of the task with the lowest number run first (0 is the highest); those of the same priority, and after them those whose task states none, run in the order of the configuration. Before, the priority was read and not used. A configuration whose tasks state different priorities, as every PLCopen XML project does, may now run its programs in another order; one that states none, or the same for all, runs as before. `GET /api/devices/{name}` shows the priority of each program.

### Fixed

- `HeartbeatCounter` of `lib:control` keeps its period: a count no longer comes up to a scan later than the one before, which made the counter slow by a few percent.

## [0.2.0] - 2026-12-15

### Added

- `[hardware]` in vendors hw specs: what the device is and does, its processor, the time of an instruction on bits, on words and in floating point, and the system's share of a scan. The emulator counts the instructions of each scan and ends the scan when the hardware would: the requests that wait for the end of a scan are served then, and the next scan starts no sooner.
- The processors of the Modicon (BMX P34 2020), Siemens (CPU 1214C) and GE (IC695CPE305) vendors hw specs, from their data sheets, and a description of the hardware of every vendor.
- `scan = 0`: a cyclic task, whose next scan starts as soon as the last one ends.
- `map_keys` in a site: the keys its maps carry for another program, taken in silence.
- Durations in microseconds and nanoseconds (`0.08us`, `60ns`).
- The REST API shows the instructions of a device's last scan and how long it takes on the hardware.
- `plc_emu::cli`: the command line as a library, and `main_as`, which runs it under the name and version of another binary.
- Register maps: the `string` type, text of a given `length`, two characters a register, which programs see as a `STRING`; and `initial`, what a value holds when the device starts. Scenarios, the REST API and a site's `initial` take text for a string.
- The example's drives show their model and their status in words.

### Changed

- The Siemens and GE vendor hw scan cyclically, as OB1 and a normal sweep do, instead of every 10 and 20 ms.

## [0.1.0] - 2026-12-15

### Added

- `plc-emu`: Modbus TCP devices that run their programs a scan at a time behind register maps, with the vendor of a family of controllers; the commands `run`, `check`, `test`, `probe`, `vendors`, `libraries` and `convert`.
- Structured Text: programs, function blocks, functions, the standard function blocks, configurations and tasks; `plc-emu check` finds the errors, wrong types of call inputs and outputs among them.
- Ladder and function block diagram from PLCopen XML, converted to Structured Text.
- Register maps in TOML: Modicon addresses, data types, scale and offset, access, ranges, bit fields and alarms.
- Vendors: generic, Schneider Electric Modicon, Rockwell Logix, GE Fanuc / PACSystems, Siemens S7, Beckhoff TwinCAT, CODESYS and OpenPLC, each with the documents its values come from.
- The world: programs that simulate the process the devices control.
- Scenario tests in TOML, run through Modbus.
- A REST API to read the devices, set and force values, change variables and make a device go silent, answer exceptions or slow down.
- `plc-emu probe`: measures a real controller with reads only, and drafts a vendor from what it sees.
- The `lib:control` library of function blocks, and a pump station example.
