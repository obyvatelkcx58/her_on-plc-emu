use std::{io, path::Path, time::Duration};

use plc_emu_modbus::{Endpoint, Unit};
use plc_emu_serial::Port;
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{Instant, interval, sleep, sleep_until},
};

use crate::{
    Asked, Serial,
    frame::{MAX_FRAME, frame, take},
};

/// How long a frame may stop half-way. A USB adapter hands on what it hears in pieces, up to
/// 16 ms apart for a common one, so a silence that ends no frame may be one between pieces.
const PIECES: Duration = Duration::from_millis(50);

/// How many requests wait for a device that is at work on one.
const WAITING: usize = 8;

/// How many times in a row what came made no frame before the log says so. Once is nothing: a
/// port that is opened hears the end of a frame, or a click.
const SUSPECT: u32 = 3;

/// A serial line that is open.
#[derive(Debug)]
pub struct Line {
    serial: Serial,
    port: Port,
}

impl Line {
    /// Opens the port of `serial`, or makes its pseudo-terminal.
    pub fn open(serial: &Serial) -> io::Result<Line> {
        let port = match serial.pseudo_terminal() {
            None => Port::open(Path::new(&serial.port), &serial.settings())?,
            Some(link) => Port::pseudo(link)?,
        };
        let serial = serial.clone();
        Ok(Line { serial, port })
    }

    /// Serves `endpoints` on the line, until its port fails. Drop the future to stop.
    pub async fn serve(mut self, endpoints: Vec<Endpoint>) -> io::Result<()> {
        let silence = self.serial.silence();
        let character = (self.serial.pseudo_terminal()).map(|_| self.serial.character());
        let (answer, mut answers) = mpsc::channel(WAITING);
        let mut devices = JoinSet::new();
        let mut units = Vec::new();
        for endpoint in endpoints {
            let (ask, requests) = mpsc::channel(WAITING);
            units.push((endpoint.unit_id, ask));
            devices.spawn(work(endpoint, requests, answer.clone(), character));
        }

        let mut heard = Vec::new();
        let mut piece = [0; MAX_FRAME];
        let mut last = Instant::now();
        let mut ended = true;
        let mut broken = 0;
        let mut second = interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                count = self.port.read(&mut piece) => {
                    let count = count?;
                    if count == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    if last.elapsed() > silence + PIECES && !heard.is_empty() {
                        tracing::debug!("{}: {} bytes make no frame", self.serial, heard.len());
                        heard.clear();
                        broken += 1;
                        if broken == SUSPECT {
                            tracing::warn!(
                                "{}: what comes makes no frames: does the master use this baud \
                                 rate and parity?",
                                self.serial
                            );
                        }
                    }
                    heard.extend(&piece[..count]);
                    (last, ended) = (Instant::now(), false);
                    if heard.len() >= MAX_FRAME && hand_out(&mut heard, &units) {
                        broken = 0;
                    }
                }
                () = sleep_until(last + silence), if !ended => {
                    ended = true;
                    if hand_out(&mut heard, &units) {
                        broken = 0;
                    }
                }
                Some(frame) = answers.recv() => match self.port.write(&frame).await {
                    Ok(count) if count == frame.len() => {}
                    other => tracing::debug!("{}: an answer was not sent: {other:?}", self.serial),
                },
                _ = second.tick() => self.port.unlock(),
            }
        }
    }
}

/// Gives the devices the requests that came for them, and says whether a frame came at all.
fn hand_out(heard: &mut Vec<u8>, units: &[(u8, mpsc::Sender<Asked>)]) -> bool {
    let ours = |unit| unit == 0 || units.iter().any(|(id, _)| *id == unit);
    let mut came = false;
    while let Some((unit, pdu)) = take(heard, ours) {
        came = true;
        for (_, ask) in units.iter().filter(|(id, _)| unit == 0 || unit == *id) {
            if ask.try_send((pdu.clone(), unit == 0)).is_err() {
                tracing::debug!("unit {unit} is busy: a request is lost");
            }
        }
    }
    // What is longer than a frame is none.
    heard.drain(..heard.len().saturating_sub(MAX_FRAME - 1));
    came
}

/// A device at work: it takes its requests one after another. `character` is how long one takes
/// on the wire, where the port itself takes no time.
async fn work(
    endpoint: Endpoint,
    mut requests: mpsc::Receiver<Asked>,
    answers: mpsc::Sender<Vec<u8>>,
    character: Option<Duration>,
) {
    let character = character.filter(|_| !endpoint.device.time().is_simulated());
    let pass = async |bytes: usize| {
        if let Some(character) = character {
            sleep(character * bytes as u32).await;
        }
    };
    let unit_id = endpoint.unit_id;
    let unit = Unit::from(endpoint);
    while let Some((pdu, to_all)) = requests.recv().await {
        // The unit id and the CRC go over the wire too.
        pass(pdu.len() + 3).await;
        let answer = unit.answer_pdu(pdu).await;
        if let Some(pdu) = answer.filter(|_| !to_all) {
            let frame = frame(unit_id, &pdu);
            pass(frame.len()).await;
            if answers.send(frame).await.is_err() {
                return;
            }
        }
    }
}
