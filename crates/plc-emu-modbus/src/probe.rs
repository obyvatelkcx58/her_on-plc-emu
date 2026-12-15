//! A probe: asks a real controller, and says how it behaves on the wire.
//!
//! What a manual does not say (how long an answer takes, whether answers wait for the end of
//! the scan, what a gap in the memory reads as) can be seen from outside. The probe sees it
//! with reads only: functions 1, 2, 3, 4, 17 and 43. It never sends a function that writes.
//! Its report can be turned into the draft of a personality.

use std::{
    fmt::Write as _,
    net::SocketAddr,
    time::{Duration, Instant},
};

use plc_emu_core::Rng;
use tokio::time::timeout;
use tokio_modbus::{
    Request, Response, Slave,
    client::{Client as _, Context, tcp},
    prelude::ReadCode,
};

/// What to ask, and how much of it.
#[derive(Debug, Clone)]
pub struct Options {
    /// The unit id to ask.
    pub unit: u8,
    /// A holding register that exists: the reads that are timed ask for it.
    pub address: u16,
    /// How many requests each series of timed requests has.
    pub samples: u32,
    /// How long to wait for one answer.
    pub timeout: Duration,
    /// A holding register whose value changes, to see how often it does.
    pub watch: Option<u16>,
    /// How long to watch it.
    pub watch_for: Duration,
    /// How many connections to open at once, to find the limit; 0 leaves the test out. On a
    /// controller in service this can lock another master out for a moment.
    pub connections: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            unit: 1,
            address: 0,
            samples: 200,
            timeout: Duration::from_secs(2),
            watch: None,
            watch_for: Duration::from_secs(10),
            connections: 0,
        }
    }
}

/// How one request was answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// With what was asked for.
    Answer,
    /// With an exception.
    Exception(u8),
    /// Not at all.
    Silent,
    /// The connection failed.
    Failed(String),
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::Answer => f.write_str("answered"),
            Outcome::Exception(code) => {
                let name = match code {
                    1 => "illegal function",
                    2 => "illegal data address",
                    3 => "illegal data value",
                    4 => "device failure",
                    6 => "device busy",
                    0x0A => "gateway path unavailable",
                    0x0B => "gateway target failed to respond",
                    _ => "exception",
                };
                write!(f, "exception {code:02X} ({name})")
            }
            Outcome::Silent => f.write_str("no answer"),
            Outcome::Failed(why) => write!(f, "failed: {why}"),
        }
    }
}

/// How long answers took, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Latency {
    /// How many answers were timed.
    pub count: usize,
    /// The quickest.
    pub min: f64,
    /// The one in the middle.
    pub median: f64,
    /// The one 95 in 100 are quicker than.
    pub p95: f64,
    /// The slowest.
    pub max: f64,
}

impl Latency {
    /// The figures of `samples`, in milliseconds.
    pub fn of(samples: &[f64]) -> Latency {
        if samples.is_empty() {
            return Latency::default();
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |part: f64| sorted[((sorted.len() - 1) as f64 * part).round() as usize];
        Latency {
            count: sorted.len(),
            min: sorted[0],
            median: at(0.5),
            p95: at(0.95),
            max: sorted[sorted.len() - 1],
        }
    }
}

impl std::fmt::Display for Latency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "min {:.1} ms, median {:.1} ms, 95% under {:.1} ms, max {:.1} ms ({} answers)",
            self.min, self.median, self.p95, self.max, self.count
        )
    }
}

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

    /// The draft of a personality that behaves as the probe saw. What the probe cannot see
    /// (the functions that write, the byte order) is left to the reader.
    pub fn personality(&self) -> String {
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

/// Whether a request only reads. The probe sends nothing else.
fn reads_only(request: &Request<'_>) -> bool {
    matches!(
        request,
        Request::ReadCoils(..)
            | Request::ReadDiscreteInputs(..)
            | Request::ReadHoldingRegisters(..)
            | Request::ReadInputRegisters(..)
            | Request::ReportServerId
            | Request::ReadDeviceIdentification(..)
    )
}

/// A connection that is made again after an answer that did not come: a late answer would
/// otherwise be taken for the next one.
struct Line {
    target: SocketAddr,
    unit: u8,
    wait: Duration,
    context: Option<Context>,
}

impl Line {
    async fn ask(&mut self, request: Request<'static>) -> (Outcome, Option<Response>) {
        if !reads_only(&request) {
            return (Outcome::Failed("the probe only reads".into()), None);
        }
        if self.context.is_none() {
            match timeout(self.wait, tcp::connect_slave(self.target, Slave(self.unit))).await {
                Ok(Ok(context)) => self.context = Some(context),
                Ok(Err(error)) => return (Outcome::Failed(error.to_string()), None),
                Err(_) => return (Outcome::Failed("the connection timed out".into()), None),
            }
        }
        let Some(context) = self.context.as_mut() else {
            return (Outcome::Failed("not connected".into()), None);
        };
        match timeout(self.wait, context.call(request)).await {
            Ok(Ok(Ok(response))) => (Outcome::Answer, Some(response)),
            Ok(Ok(Err(exception))) => (Outcome::Exception(exception.into()), None),
            Ok(Err(error)) => {
                self.context = None;
                (Outcome::Failed(error.to_string()), None)
            }
            Err(_) => {
                self.context = None;
                (Outcome::Silent, None)
            }
        }
    }

    async fn read(&mut self, address: u16, count: u16) -> (Outcome, Vec<u16>) {
        match self
            .ask(Request::ReadHoldingRegisters(address, count))
            .await
        {
            (outcome, Some(Response::ReadHoldingRegisters(words))) => (outcome, words),
            (outcome, _) => (outcome, Vec::new()),
        }
    }

    /// Times `samples` reads of one register, each after the pause `pause` gives.
    async fn time(
        &mut self,
        address: u16,
        samples: u32,
        mut pause: impl FnMut() -> Duration,
    ) -> Vec<f64> {
        let mut took = Vec::new();
        for _ in 0..samples {
            let wait = pause();
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let begun = Instant::now();
            if self.read(address, 1).await.0 == Outcome::Answer {
                took.push(begun.elapsed().as_secs_f64() * 1000.0);
            }
        }
        took
    }
}

/// Probes the controller at `target`.
pub async fn probe(target: SocketAddr, options: &Options) -> Report {
    let mut report = Report {
        target: target.to_string(),
        unit: options.unit,
        address: options.address,
        ..Report::default()
    };
    let mut line = Line {
        target,
        unit: options.unit,
        wait: options.timeout,
        context: None,
    };
    let at = options.address;

    // Which functions it knows, and what it says it is.
    let reads = [
        (1, Request::ReadCoils(0, 1)),
        (2, Request::ReadDiscreteInputs(0, 1)),
        (3, Request::ReadHoldingRegisters(at, 1)),
        (4, Request::ReadInputRegisters(at, 1)),
    ];
    for (function, request) in reads {
        let (outcome, _) = line.ask(request).await;
        if let Outcome::Failed(_) = outcome
            && function == 1
        {
            report.functions.push((function, outcome));
            return report;
        }
        report.functions.push((function, outcome));
    }
    let (outcome, response) = line.ask(Request::ReportServerId).await;
    if let Some(Response::ReportServerId(id, run, rest)) = response {
        report.server_id = Some((id, run, String::from_utf8_lossy(&rest).into_owned()));
    }
    report.functions.push((17, outcome));
    let mut first = None;
    for code in [ReadCode::Basic, ReadCode::Regular] {
        let mut object = 0;
        for _ in 0..8 {
            let (outcome, response) = line
                .ask(Request::ReadDeviceIdentification(code, object))
                .await;
            first.get_or_insert(outcome);
            let Some(Response::ReadDeviceIdentification(answer)) = response else {
                break;
            };
            for found in &answer.device_id_objects {
                let value = String::from_utf8_lossy(&found.value).into_owned();
                if !report.identity.iter().any(|(id, _)| *id == found.id) {
                    report.identity.push((found.id, value));
                }
            }
            if !answer.more_follows {
                break;
            }
            object = answer.next_object_id;
        }
    }
    report.identity.sort();
    report
        .functions
        .push((43, first.unwrap_or(Outcome::Silent)));

    // How much one read takes, and what is past the memory.
    if line.read(at, 125).await.0 == Outcome::Answer {
        report.largest_read = Some(125);
        report.over_limit = Some(line.read(at, 126).await.0);
    } else {
        let (mut low, mut high) = (0_u16, 125_u16);
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if line.read(at, middle).await.0 == Outcome::Answer {
                low = middle;
            } else {
                high = middle;
            }
        }
        report.largest_read = (low > 0).then_some(low);
    }
    for register in [9_998_u16, 39_999, 65_535] {
        report.far.push((register, line.read(register, 1).await.0));
    }
    // Holding, input, holding: only words that stood still between the two tell anything.
    for _ in 0..3 {
        let before = line.read(at, 4).await;
        let input = match line.ask(Request::ReadInputRegisters(at, 4)).await {
            (Outcome::Answer, Some(Response::ReadInputRegisters(words))) => words,
            _ => break,
        };
        let after = line.read(at, 4).await;
        if before.0 != Outcome::Answer || after.0 != Outcome::Answer {
            break;
        }
        if before.1 == after.1 {
            report.same_words = Some(before.1 == input);
            break;
        }
    }

    // Another unit id, on a connection of its own and with less patience.
    let other = if options.unit >= 247 {
        1
    } else {
        options.unit + 1
    };
    let mut aside = Line {
        target,
        unit: other,
        wait: options.timeout.min(Duration::from_secs(1)),
        context: None,
    };
    report.other_unit = Some(aside.read(at, 1).await.0);
    drop(aside);

    // How long an answer takes: asked one right after the other, then at any moment.
    let back_to_back = line.time(at, options.samples, || Duration::ZERO).await;
    report.back_to_back = Latency::of(&back_to_back);
    let span = (report.back_to_back.median * 2.0).clamp(20.0, 500.0);
    let mut rng = Rng::new();
    let spaced = line
        .time(at, options.samples, || {
            Duration::from_secs_f64(rng.unit() * span / 1000.0)
        })
        .await;
    report.spaced = Latency::of(&spaced);
    // Served once a scan: a request that follows an answer waits a whole scan, so the middle
    // of the first series is the scan; one that comes at any moment waits part of it, so the
    // second series spreads from almost nothing up to the scan.
    let (whole, part) = (report.back_to_back.median, report.spaced);
    if part.count > 0
        && whole > 2.0
        && whole > 3.0 * part.min.max(0.3)
        && part.p95 > 0.5 * whole
        && part.p95 < 1.6 * whole
    {
        report.scan = Some(whole / 1000.0);
    }

    // How often a value changes.
    if let Some(register) = options.watch {
        let begun = Instant::now();
        let mut last: Option<(Vec<u16>, Instant)> = None;
        let mut between = Vec::new();
        while begun.elapsed() < options.watch_for {
            let (outcome, words) = line.read(register, 1).await;
            if outcome != Outcome::Answer {
                break;
            }
            let now = Instant::now();
            match &last {
                Some((before, since)) if *before != words => {
                    between.push(now.duration_since(*since).as_secs_f64() * 1000.0);
                    last = Some((words, now));
                }
                Some(_) => {}
                None => last = Some((words, now)),
            }
        }
        // The first is from an unknown moment of the value's life: it is not a period.
        let between = between.get(1..).unwrap_or_default();
        let figures = Latency::of(between);
        report.changes = Some((figures.min, figures.median, between.len()));
    }

    // How many masters it takes. The probe's own connection is closed first, so that it does
    // not take a place; another master's connection does, and is counted out.
    if options.connections > 0 {
        line.context = None;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut open = Vec::new();
        let mut answered = 0;
        for _ in 0..options.connections {
            let mut one = Line {
                target,
                unit: options.unit,
                wait: options.timeout.min(Duration::from_secs(1)),
                context: None,
            };
            if one.read(at, 1).await.0 != Outcome::Answer {
                break;
            }
            answered += 1;
            open.push(one);
        }
        let first_alive = match open.first_mut() {
            Some(first) => first.read(at, 1).await.0 == Outcome::Answer,
            None => false,
        };
        report.connections = Some((answered, options.connections, first_alive));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_only_reads() {
        assert!(reads_only(&Request::ReadHoldingRegisters(0, 1)));
        assert!(reads_only(&Request::ReportServerId));
        assert!(!reads_only(&Request::WriteSingleRegister(0, 1)));
        assert!(!reads_only(&Request::WriteSingleCoil(0, true)));
        assert!(!reads_only(&Request::WriteMultipleRegisters(
            0,
            vec![1].into()
        )));
        assert!(!reads_only(&Request::WriteMultipleCoils(
            0,
            vec![true].into()
        )));
        assert!(!reads_only(&Request::MaskWriteRegister(0, 0, 0)));
        assert!(!reads_only(&Request::ReadWriteMultipleRegisters(
            0,
            1,
            0,
            vec![1].into()
        )));
        assert!(!reads_only(&Request::Custom(8, vec![0, 1].into())));
    }

    #[test]
    fn latency_figures() {
        let figures = Latency::of(&[5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(
            (figures.min, figures.median, figures.max, figures.count),
            (1.0, 3.0, 5.0, 5)
        );
        assert_eq!(Latency::of(&[]), Latency::default());
    }
}
