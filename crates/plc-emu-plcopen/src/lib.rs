//! PLCopen XML to Structured Text.
//!
//! PLCopen XML (TC6 XML, IEC 61131-10) is the file format most IEC 61131-3 tools export a
//! project to: Beremiz and OpenPLC Editor keep projects in it, CODESYS, TwinCAT and others
//! export to it. This crate turns one into Structured Text that `plc-emu-st` runs:
//!
//! - data types, pointers among them, global variables, and the configuration (resources,
//!   tasks, program instances, access paths and `VAR_CONFIG`);
//! - POUs with an ST body, as they are;
//! - POUs drawn in ladder diagram (LD) or function block diagram (FBD): every rung or network
//!   becomes statements. A contact is an `AND` of the power that comes to it, parallel branches
//!   an `OR`; a coil an assignment (`S` and `R` coils an `IF`); a function an expression; a
//!   function block a call; edges a hidden `R_TRIG` or `F_TRIG`. Elements are evaluated in
//!   their execution order where the file gives one, and otherwise top to bottom, left to
//!   right, each after what it reads. A loop reads the value of the previous scan. A jump goes
//!   to its label, forwards or backwards, as [`plc_emu_st::jumps`] says;
//! - programs and function blocks drawn as a sequential function chart (SFC): every step
//!   becomes a variable of its name with `X`, whether it is active, and `T`, for how long it
//!   has been. In a scan the transitions are decided first, all on the steps that were active,
//!   then the steps change, then the actions run. Among alternatives the transition with the
//!   lowest `priority` wins, then the leftmost. A macro step runs the chart inside it.
//!   Conditions are inline ST or IL, named transitions or LD and FBD elements on the chart;
//!   actions take every qualifier of the standard (`N`, `R`, `S`, `L`, `D`, `P`, `SD`, `DS`,
//!   `SL`, `P1`, `P0`) and are a boolean variable or a body in ST, IL, LD or FBD. A body runs
//!   while its action is on, with no extra scan after it goes off;
//! - POUs in instruction list (IL), as [`plc_emu_st::il`] converts them. A transition in IL
//!   takes the current result at its end, unless it stores to its own name.
//!
//! A chart that is not drawn right is not converted, nor is IL with a mistake in it: such a POU
//! is kept with its interface and an empty body, and a warning says so.
//!
//! ```
//! let xml = r#"<project xmlns="http://www.plcopen.org/xml/tc6_0201"><types><dataTypes/><pous>
//!   <pou name="Main" pouType="program">
//!     <interface><localVars><variable name="n"><type><INT/></type></variable></localVars></interface>
//!     <body><ST><xhtml:p xmlns:xhtml="http://www.w3.org/1999/xhtml">n := n + 1;</xhtml:p></ST></body>
//!   </pou></pous></types></project>"#;
//! let converted = plc_emu_plcopen::to_st(xml, "main.xml").unwrap();
//! assert!(converted.st.contains("PROGRAM Main"));
//! assert!(converted.st.contains("n := n + 1;"));
//! ```

mod aliases;
mod convert;
mod declarations;
mod elements;
mod models;
mod network;
mod sfc;
#[cfg(test)]
mod tests;
mod xml;

pub(crate) use aliases::*;
pub use convert::*;
pub(crate) use declarations::*;
pub(crate) use elements::*;
pub use models::*;
pub(crate) use network::*;
pub(crate) use xml::*;
