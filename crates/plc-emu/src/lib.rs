//! The emulator: a site of devices that run IEC 61131-3 programs and answer Modbus TCP and RTU as
//! the controllers they stand for do.
//!
//! - [`site`] reads a site file: the devices, what each runs, the world they sit in.
//! - [`runtime`] runs the scan cycles.
//! - [`launch`] puts a site on the network, with its REST API ([`api`]).
//! - [`link`] joins the processes that run a site in parts, and [`split`] starts them.
//! - [`retain`] keeps what outlives the emulator in a file.
//! - [`scenario`] runs scenario tests against a site.
//! - [`cli`] is the command line of `plc-emu`.

pub mod api;
pub mod cli;
pub mod launch;
pub mod link;
pub mod retain;
pub mod runtime;
pub mod scenario;
pub mod site;
pub mod sources;
pub mod split;
