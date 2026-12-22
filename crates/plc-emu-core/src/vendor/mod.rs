//! Vendors: how a family of controllers behaves on the wire, whatever its program does.
//!
//! A vendor is a TOML file. [`Vendor::default`] is the `generic` one; the files in
//! `vendors/` are built in ([`Vendor::builtin`]), and a site may name a file of its
//! own. Every key is optional and takes the generic value when left out:
//!
//! ```toml
//! name = "schneider-modicon"
//! byte_order = "CDAB"            # of the values whose map does not say
//! scan = "50ms"                  # the scan cycle, unless the site sets one
//! functions = [1, 2, 3, 4, 5, 6, 15, 16, 23, 43]
//!
//! [addressing]
//! words = 32464                  # registers 0..words exist even where the map names nothing
//! unmapped_read = "illegal-address"
//! shared_registers = true        # functions 3 and 4 read the same words
//!
//! [connections]
//! max = 16
//!
//! [timing]
//! delay = "2ms"                  # every answer waits this long, and up to `jitter` more
//! answer = "end-of-scan"         # requests are served between scans
//! per_scan = 8                   # and no more than this many of them a scan
//!
//! [hardware]                     # what makes a scan take as long as on the real processor
//! description = "BMX P34 2020: the processor of a Modicon M340 rack"
//! cpu = "BMX P34 2020"
//! bit = "0.123us"                # one instruction on bits, on words, in floating point
//! word = "0.217us"
//! float = "1us"
//! overhead = "0.7ms"             # the system's share of each scan
//!
//! [iec."%MW"]                    # where a program's %MW100 lives
//! area = "holding-register"
//!
//! [iec."%IW"]
//! area = "input-register"
//! levels = [64, 1]               # an address has two numbers: %IW2.5 is register 2 * 64 + 5
//! ```

mod enums;
mod models;
mod vendor_internal;

pub use enums::*;
pub use models::*;
