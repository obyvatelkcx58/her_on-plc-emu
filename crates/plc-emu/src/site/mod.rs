//! A site: the devices to emulate, what each of them runs, and the world they sit in, from one
//! TOML file. Paths in it are relative to the file.
//!
//! ```toml
//! [site]
//! name = "demo"
//! http = "127.0.0.1:8080"          # the REST API; left out, there is none
//! seed = 1                          # jitter and EMU_RANDOM() draw the same numbers every run
//! time_scale = 1.0                  # 10: ten seconds of the process pass in one
//! map_keys = ["tag"]                # keys the maps carry for another program: taken in silence
//! retain = "state/retain.json"      # where `plc-emu run` keeps the values that outlive it: the
//!                                   # RETAIN variables, the values of the maps marked retain;
//!                                   # left out, every start is a cold one
//!
//! [world]                           # programs that simulate the process, not a device
//! programs = ["world/process.st"]
//! scan = "100ms"
//!
//! [[devices]]
//! name = "plc"
//! listen = "0.0.0.0:5020"           # Modbus TCP
//! serial = { port = "/dev/ttyUSB0", baud = 19200, parity = "even", stop_bits = 1 }
//!                                   # Modbus RTU, beside listen or in its place; without the two
//!                                   # the device is not on the network. The devices of one port
//!                                   # share its line. All but the port may be left out: these are
//!                                   # the defaults, 2 stop bits where parity is "none". The port
//!                                   # "pty:line" is a pseudo-terminal, which a master on this
//!                                   # host opens at the path line
//! unit_id = 1
//! vendor = "schneider-modicon" # a built-in one, or a file
//! maps = ["maps/plc.toml"]
//! programs = ["lib:control", "st/plc.st"]  # ST or IL, PLCopen XML (ladder, FBD, SFC, IL), or a
//!                                        # library built into the emulator
//! scan = "50ms"                     # left out, the tasks' interval or the vendor's scan;
//!                                   # 0: cyclic, the next scan as soon as the last one ends
//! params = { FLOW_MAX = 400.0 }     # global variables of the programs, set from here
//! initial = { level = 55.0 }        # values of the map at start; an array's name sets every
//!                                   # element, "arr[3]" one
//! access = { flow = "read-write" }  # what a master may do, against the map
//! overrides = { timing = { delay = "5ms" }, clock = { offset = -2.5 } }   # of the vendor
//! replicate = 3                     # plc-1, plc-2, plc-3, at unit ids 1, 2 and 3
//! on_fault = "stop"                 # a program error stops the device (stop), or is logged (continue)
//! ```

mod aliases;
mod enums;
mod models;
mod parts;
mod site_internal;
#[cfg(test)]
mod tests;
mod values;
mod vendors;

pub use enums::*;
pub use models::*;
pub use site_internal::*;
pub use values::*;
use vendors::*;
