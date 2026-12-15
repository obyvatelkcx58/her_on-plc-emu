# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-15

### Added

- `plc-emu`: Modbus TCP devices that run their programs a scan at a time behind register maps, with the personality of a family of controllers; the commands `run`, `check`, `test`, `probe`, `personalities`, `libraries` and `convert`.
- Structured Text: programs, function blocks, functions, the standard function blocks, configurations and tasks; `plc-emu check` finds the errors, wrong types of call inputs and outputs among them.
- Ladder and function block diagram from PLCopen XML, converted to Structured Text.
- Register maps in TOML: Modicon addresses, data types, scale and offset, access, ranges, bit fields and alarms.
- Personalities: generic, Schneider Electric Modicon, Rockwell Logix, GE Fanuc / PACSystems, Siemens S7, Beckhoff TwinCAT, CODESYS and OpenPLC, each with the documents its values come from.
- The world: programs that simulate the process the devices control.
- Scenario tests in TOML, run through Modbus.
- A REST API to read the devices, set and force values, change variables and make a device go silent, answer exceptions or slow down.
- `plc-emu probe`: measures a real controller with reads only, and drafts a personality from what it sees.
- The `lib:control` library of function blocks, and a pump station example.
