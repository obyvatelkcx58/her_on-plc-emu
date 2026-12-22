//! The command line of `plc-emu`: run a site of emulated controllers, check one, probe a real
//! controller, convert PLCopen XML or Structured Text, run scenario tests. [`main`] is the
//! binary's; [`main_as`] runs the same under the name and version of another binary.

mod check;
mod cli_internal;
mod convert;
mod enums;
mod libraries;
mod models;
mod probe;
mod run;
mod test;
mod vendors;

use check::*;
pub use cli_internal::*;
use convert::*;
use enums::*;
use libraries::*;
use models::*;
use probe::*;
use run::*;
use test::*;
use vendors::*;
