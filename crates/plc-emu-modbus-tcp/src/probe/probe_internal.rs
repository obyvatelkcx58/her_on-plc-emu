use std::{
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

use crate::probe::{Latency, Options, Outcome, Report};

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
