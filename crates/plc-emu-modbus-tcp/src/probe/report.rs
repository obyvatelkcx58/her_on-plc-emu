use std::fmt::Write as _;

use crate::probe::{Latency, Outcome};

/// What the probe saw.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The address asked.
    pub target: String,
    /// The unit id asked.
    pub unit: u8,
    /// The holding register the timed reads asked for.
    pub address: u16,
    /// How each function it tried was answered: 1, 2, 3, 4, 17, 43.
    pub functions: Vec<(u8, Outcome)>,
    /// The identification objects of function 43/14, by number.
    pub identity: Vec<(u8, String)>,
    /// What function 17 reports: the server id, whether it runs, and the rest as text.
    pub server_id: Option<(u8, bool, String)>,
    /// The most holding registers one read got at `address`.
    pub largest_read: Option<u16>,
    /// What a read of 126 registers got, when 125 were read.
    pub over_limit: Option<Outcome>,
    /// What a read of some far holding registers got, by register.
    pub far: Vec<(u16, Outcome)>,
    /// What a request to another unit id got.
    pub other_unit: Option<Outcome>,
    /// Whether functions 3 and 4 read the same words at `address`.
    pub same_words: Option<bool>,
    /// Requests sent one right after the other.
    pub back_to_back: Latency,
    /// Requests sent after pauses of random length.
    pub spaced: Latency,
    /// The scan cycle in seconds, when the answers look served once a scan.
    pub scan: Option<f64>,
    /// How often the watched register changed, in milliseconds: the shortest and the middle
    /// time between two changes, and how many changes were seen.
    pub changes: Option<(f64, f64, usize)>,
    /// How many connections answered at once, out of how many were tried, and whether the
    /// first one still answered after the last was opened. The connections other masters hold
    /// at the time are not in the count.
    pub connections: Option<(u32, u32, bool)>,
}

impl Report {
    /// Whether the answers look served once a scan.
    pub fn end_of_scan(&self) -> bool {
        self.scan.is_some()
    }

    /// The draft of a vendor that behaves as the probe saw. What the probe cannot see
    /// (the functions that write, the byte order) is left to the reader.
    pub fn vendor(&self) -> String {
        let mut text = String::new();
        let _ = writeln!(
            text,
            "# Drafted by `plc-emu probe` from {} unit {}.",
            self.target, self.unit
        );
        let _ = writeln!(
            text,
            "# Check every value. Not seen from outside and left at the generic value:"
        );
        let _ = writeln!(
            text,
            "# the functions that write, the byte order, the limits of a write.\n"
        );
        let _ = writeln!(text, "name = \"probed\"");
        let _ = writeln!(
            text,
            "description = \"As `plc-emu probe` saw {}.\"",
            self.target
        );
        if let Some(scan) = self.scan {
            let _ = writeln!(text, "scan = \"{:.0}ms\"", scan * 1000.0);
        }
        let known: Vec<String> = self
            .functions
            .iter()
            .filter(|(_, outcome)| {
                !matches!(
                    outcome,
                    Outcome::Exception(1) | Outcome::Silent | Outcome::Failed(_)
                )
            })
            .map(|(function, _)| function.to_string())
            .collect();
        let _ = writeln!(
            text,
            "functions = [{}, 5, 6, 15, 16]   # 5, 6, 15 and 16 were not tried",
            known.join(", ")
        );
        match &self.other_unit {
            Some(Outcome::Answer) => {
                let _ = writeln!(text, "unit_id = \"any\"");
            }
            Some(other) => {
                let _ = writeln!(text, "unit_id = \"strict\"");
                let unknown = match other {
                    Outcome::Exception(0x0A) => "gateway-path-unavailable",
                    Outcome::Exception(0x0B) => "gateway-target-failed",
                    _ => "silent",
                };
                let _ = writeln!(text, "unknown_unit = \"{unknown}\"");
            }
            None => {}
        }
        if let (Some(largest), Some(Outcome::Exception(3))) = (self.largest_read, &self.over_limit)
        {
            let _ = writeln!(text, "\n[limits]\nread_registers = {largest}");
        }
        let _ = writeln!(text, "\n[addressing]");
        if !self.far.is_empty() {
            let zero = self
                .far
                .iter()
                .all(|(_, outcome)| *outcome == Outcome::Answer);
            let read = if zero { "zero" } else { "illegal-address" };
            let _ = writeln!(
                text,
                "unmapped_read = \"{read}\"   # from {} far registers",
                self.far.len()
            );
        }
        if let Some(same) = self.same_words {
            let _ = writeln!(text, "shared_registers = {same}");
        }
        if let Some((answered, tried, first_alive)) = self.connections {
            let _ = writeln!(text, "\n[connections]");
            if answered < tried {
                let _ = writeln!(text, "max = {answered}");
                let overflow = if first_alive { "refuse" } else { "drop-oldest" };
                let _ = writeln!(text, "overflow = \"{overflow}\"");
            } else {
                let _ = writeln!(text, "max = 0   # all {tried} that were tried answered");
            }
        }
        let _ = writeln!(text, "\n[timing]");
        let quick = if self.end_of_scan() {
            self.spaced
        } else {
            self.back_to_back
        };
        let _ = writeln!(text, "delay = \"{:.1}ms\"", quick.min);
        if self.end_of_scan() {
            let _ = writeln!(text, "answer = \"end-of-scan\"");
        } else {
            let _ = writeln!(
                text,
                "jitter = \"{:.1}ms\"",
                (quick.p95 - quick.min).max(0.0)
            );
            let _ = writeln!(text, "answer = \"immediate\"");
        }
        if !self.identity.is_empty() || self.server_id.is_some() {
            let _ = writeln!(text, "\n[identity]");
            let keys = [
                "vendor_name",
                "product_code",
                "revision",
                "vendor_url",
                "product_name",
                "model_name",
                "application_name",
            ];
            for (id, value) in &self.identity {
                if let Some(key) = keys.get(usize::from(*id)) {
                    let _ = writeln!(text, "{key} = {value:?}");
                }
            }
            if let Some((id, _, _)) = self.server_id {
                let _ = writeln!(text, "server_id = {id}");
            }
        }
        text
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{} unit {}, read only", self.target, self.unit)?;
        writeln!(f, "\nFunctions")?;
        for (function, outcome) in &self.functions {
            writeln!(f, "  {function:>2}  {outcome}")?;
        }
        if !self.identity.is_empty() {
            writeln!(f, "\nIdentification (function 43/14)")?;
            for (id, value) in &self.identity {
                writeln!(f, "  {id:#04x}  {value}")?;
            }
        }
        if let Some((id, run, rest)) = &self.server_id {
            let state = if *run { "running" } else { "stopped" };
            writeln!(f, "\nServer id (function 17): {id}, {state} {rest}")?;
        }
        writeln!(f, "\nMemory, at holding register {}", self.address)?;
        match (self.largest_read, &self.over_limit) {
            (Some(count), Some(over)) => {
                writeln!(f, "  one read takes {count} registers; one more: {over}")?
            }
            (Some(count), None) => {
                writeln!(f, "  the longest read that was answered: {count} registers")?
            }
            _ => writeln!(f, "  no read was answered")?,
        }
        for (register, outcome) in &self.far {
            writeln!(f, "  holding register {register}: {outcome}")?;
        }
        if let Some(same) = self.same_words {
            let says = if same {
                "the same words"
            } else {
                "different words"
            };
            writeln!(f, "  functions 3 and 4 read {says}")?;
        }
        if let Some(other) = &self.other_unit {
            writeln!(f, "\nAnother unit id: {other}")?;
        }
        writeln!(f, "\nTiming")?;
        writeln!(f, "  one right after the other: {}", self.back_to_back)?;
        writeln!(f, "  after random pauses:       {}", self.spaced)?;
        match self.scan {
            Some(scan) => writeln!(
                f,
                "  answers look served once a scan, of about {:.0} ms: a request that follows an \
                 answer waits a whole scan, one that comes at any moment waits part of one",
                scan * 1000.0
            )?,
            None => writeln!(f, "  answers do not wait for a scan")?,
        }
        match self.changes {
            Some((_, _, 0)) => writeln!(f, "  the watched register did not change")?,
            Some((shortest, middle, count)) => writeln!(
                f,
                "  the watched register changed {count} times: every {middle:.0} ms, {shortest:.0} ms at \
                 the least"
            )?,
            None => {}
        }
        if let Some((answered, tried, first_alive)) = self.connections {
            write!(f, "\nConnections: {answered} of {tried} answered at once")?;
            if answered < tried {
                let how = if first_alive {
                    "the new one is refused"
                } else {
                    "the oldest is closed"
                };
                write!(f, "; over the limit {how}")?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}
