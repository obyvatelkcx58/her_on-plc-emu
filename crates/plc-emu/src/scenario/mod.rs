//! Scenario tests: a site started on free ports, and steps that write, wait and check through
//! Modbus, as a master would, so that the maps, the vendor and the programs are tested
//! together.
//!
//! ```toml
//! [scenario]
//! name = "speed limit"
//! site = "../site.toml"          # relative to this file
//! device = "plc"                 # the device of the steps that do not name one
//! time = "simulated"             # or "real", the default: see below
//! timeout = "1s"                 # how long an answer may take; 5 s when left out
//!
//! [[step]]
//! name = "a limit is taken and held"
//! write = { speedLimit = 80.0 }  # through Modbus, encoded as the map says
//! within = "10s"                 # the expectations may take this long to hold
//! expect = ["speed <= 80 ± 1", "status == 3", "40120 > 0"]
//!
//! [[step]]
//! name = "a limit out of range is refused"
//! write = { speedLimit = -5.0 }
//! refused = "illegal-value"      # the write must get this exception
//!
//! [[step]]
//! world = { "Tank.inflow" = 12.5 }  # a variable of the world's programs
//! poke = { "Main.mode" = 2 }     # a variable of the device's programs
//! set = { level = 10.0 }         # a value of the device, as its program would set it
//! wait = "2s"
//! expect = ["var:Main.state == 4", "world:Tank.inflow == 12.5"]
//!
//! [[step]]
//! name = "off the network for a minute"
//! comm = { mode = "silent", seconds = "1m" }  # as POST /api/devices/{name}/comm takes it
//! write = { speedLimit = 50.0 }
//! refused = "no-answer"          # the write gets no answer
//! expect = ["speed == no-answer", "var:Main.limit == 80"]
//! ```
//!
//! An expectation is `NAME OP VALUE`, with `OP` one of `==`, `!=`, `<`, `<=`, `>`, `>=`, and
//! `± TOLERANCE` (or `+- TOLERANCE`) after the value where `==` should allow some. `NAME` is a
//! value of the device's maps, read through Modbus, an element of an array with its indices
//! (`arr[3]`; as a key of `write` or `set` it goes in quotes: `"arr[3]" = 3.3`); a
//! Modicon address such as `40120` (the raw word); `var:PATH`, a variable of the device's
//! programs; or `world:PATH`, one of the world's.
//! Text, of a string or a `STRING`, compares with `==` or `!=` to text in quotes:
//! `serial == 'PS-0001'`; `write` and `set` give a string text as well.
//! Within a step, the values of `write` go out in the order of their names: to write in another
//! order, use a step each.
//!
//! **Refusals.** `refused` says how the device must turn the writes of its step down:
//! `illegal-function`, `illegal-address`, `illegal-value`, `device-failure`, `busy`,
//! `gateway-path-unavailable`, `gateway-target-failed`, the number of another exception, or
//! `no-answer`, when no answer may come within the `timeout` of the scenario. An expectation
//! takes the same names after `==` where a read must be turned down: `40120 == illegal-address`,
//! `speed == no-answer`.
//!
//! **Communication faults.** `comm` disturbs the device's communication before the rest of its
//! step, as `POST /api/devices/{name}/comm` does: `mode = "silent"` and the device answers
//! nothing and takes nothing that is written; `"exception"` and every request gets the exception
//! `code`, 4 when left out; `"slow"` and every answer takes `delay` longer, a second when left
//! out; `"normal"` ends it. With `seconds` it lasts so long, of the site's time. In simulated
//! time `slow` changes nothing, as a device answers at once there, and each request to a silent
//! device still takes the `timeout` of the host's time: a short one keeps the scenario quick.
//!
//! **ASSERT.** A step in which an `ASSERT` of the site's programs fails fails too, with where
//! the `ASSERT` is and what it found; one that fails before the first step fails that.
//!
//! **Time.** In real time (`time = "real"`, the default) the site runs as `plc-emu run` runs it:
//! `wait = "2s"` takes two seconds, and a step can fail on a host too busy to scan on time. In
//! simulated time (`time = "simulated"`) nothing scans by itself: `wait` and `within` move the
//! site's time on, every scan runs at its own moment of it, and the scenario takes as long as the
//! host needs to compute it, the same way every run. The expectations of `within` are checked
//! every 50 ms, of the host in real time and of the site in simulated time. Simulated time leaves
//! out what belongs to the host's: a device answers at once, whatever the `delay`, `jitter` and
//! `answer` of its vendor, `time_scale` says nothing, and a site without a `seed` takes 1.
//! `plc-emu test --time real` or `--time simulated` runs every scenario so, whatever it says.
//!
//! **Report.** `plc-emu test --report FILE` writes how it went to a file as well, as JSON, for
//! what reads the tests of a build ([`report`]). `passed` and `failed` count the steps, and a
//! scenario that did not start, which has an `error` and no steps, counts as one that failed;
//! `seconds` are of the host's time; `notes` say what else there is to know, such as a program
//! that faulted.
//!
//! ```json
//! {
//!   "failed": 1,
//!   "passed": 1,
//!   "scenarios": [
//!     {
//!       "file": "tests/limit.toml",
//!       "name": "speed limit",
//!       "notes": [],
//!       "seconds": 0.215,
//!       "steps": [
//!         { "failures": [], "name": "a limit is taken and held", "passed": true, "seconds": 0.211 },
//!         {
//!           "failures": ["write speedLimit = -5: taken, but it should be refused with illegal-value"],
//!           "name": "a limit out of range is refused",
//!           "passed": false,
//!           "seconds": 0.004
//!         }
//!       ]
//!     }
//!   ],
//!   "seconds": 0.215
//! }
//! ```

mod aliases;
mod enums;
mod expect;
mod models;
mod run;
mod scenario_internal;
#[cfg(test)]
mod tests;

use aliases::*;
pub use enums::*;
use expect::*;
pub use models::*;
use run::*;
pub use scenario_internal::*;
