//! Modbus RTU: emulated devices on a serial line.
//!
//! What a device answers is what it answers over TCP ([`plc_emu_modbus`]): its functions, its
//! limits, how long it takes. What this crate adds is the line, as *MODBUS over Serial Line,
//! Specification and Implementation Guide V1.02* (modbus.org) has it:
//!
//! - A frame is a unit id, a request or an answer, and a CRC: 256 bytes at most. A silence of 3.5
//!   characters ends it, or of 1.75 ms above 19200 baud.
//! - A device answers to its own unit id alone. No gateway answers in its place here, so what a
//!   personality says of other unit ids counts for TCP only. A frame whose CRC is wrong gets no
//!   answer either.
//! - A request to unit id 0 is for every device of the line, and none of them answers it.
//! - What [`Serial`] takes for the baud rate, the parity and the stop bits that are left out.
//!
//! The devices of a line work side by side, as real ones do: one that is slow to answer does not
//! hold up the others.
//!
//! The port is one of the host's, or a pseudo-terminal, for a master on the same host and no
//! hardware at all. Bytes take no time there, so an answer is held back for as long as it and its
//! request would take on the wire.

mod frame;
#[cfg(unix)]
mod pseudo;

use std::{fmt, io, path::Path, time::Duration};

use plc_emu_modbus::{Endpoint, Unit};
use serde::Deserialize;
use tokio::{
    io::AsyncReadExt as _,
    sync::mpsc,
    task::JoinSet,
    time::{Instant, interval, sleep, sleep_until},
};
use tokio_serial::{ClearBuffer, SerialPort as _, SerialPortBuilder, SerialStream, StopBits};

use crate::{
    frame::{MAX_FRAME, frame, take},
    pseudo::Pseudo,
};

/// What the port of a pseudo-terminal begins with.
const PSEUDO: &str = "pty:";

/// How long a frame may stop half-way. A USB adapter hands on what it hears in pieces, up to
/// 16 ms apart for a common one, so a silence that ends no frame may be one between pieces.
const PIECES: Duration = Duration::from_millis(50);

/// How many requests wait for a device that is at work on one.
const WAITING: usize = 8;

/// How many times in a row what came made no frame before the log says so. Once is nothing: a
/// port that is opened hears the end of a frame, or a click.
const SUSPECT: u32 = 3;

/// The parity bit of a character.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Parity {
    /// There is none.
    None,
    /// It makes the number of ones even.
    #[default]
    Even,
    /// It makes it odd.
    Odd,
}

/// A serial line. What is left out is as the Modbus specification has it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Serial {
    /// The port, such as `/dev/ttyUSB0`; or `pty:` and a path, for a pseudo-terminal that the
    /// master opens there.
    pub port: String,
    /// Bits a second, 19200 when left out.
    #[serde(default = "default_baud")]
    pub baud: u32,
    /// The parity bit, even when left out.
    #[serde(default)]
    pub parity: Parity,
    /// 1 or 2; when left out 1, and 2 without a parity bit.
    pub stop_bits: Option<u8>,
}

fn default_baud() -> u32 {
    19_200
}

impl Serial {
    /// Says what is wrong with it, if anything is.
    pub fn check(&self) -> Result<(), String> {
        if self.baud == 0 {
            return Err("baud must be above 0".into());
        }
        match self.stop_bits {
            None | Some(1 | 2) => Ok(()),
            Some(other) => Err(format!("stop_bits is 1 or 2, not {other}")),
        }
    }

    /// Where the master finds its pseudo-terminal, if that is what its port is.
    pub fn pseudo_terminal(&self) -> Option<&Path> {
        self.port.strip_prefix(PSEUDO).map(Path::new)
    }

    /// The same line on a pseudo-terminal at `path`.
    pub fn on_pseudo_terminal(self, path: &Path) -> Serial {
        Serial {
            port: format!("{PSEUDO}{}", path.display()),
            ..self
        }
    }

    fn stop_bits(&self) -> u8 {
        self.stop_bits.unwrap_or(match self.parity {
            Parity::None => 2,
            Parity::Even | Parity::Odd => 1,
        })
    }

    /// How long a character takes: a start bit, eight of data, the parity and the stop bits.
    fn character(&self) -> Duration {
        let bits = 9 + u8::from(self.parity != Parity::None) + self.stop_bits();
        Duration::from_secs(1) * u32::from(bits) / self.baud
    }

    /// The silence that ends a frame.
    fn silence(&self) -> Duration {
        match self.baud {
            ..=19_200 => self.character() * 7 / 2,
            _ => Duration::from_micros(1750),
        }
    }

    /// The port at `path` with these settings.
    fn at(&self, path: &str) -> SerialPortBuilder {
        tokio_serial::new(path, self.baud)
            .parity(match self.parity {
                Parity::None => tokio_serial::Parity::None,
                Parity::Even => tokio_serial::Parity::Even,
                Parity::Odd => tokio_serial::Parity::Odd,
            })
            .stop_bits(match self.stop_bits() {
                1 => StopBits::One,
                _ => StopBits::Two,
            })
    }

    /// Opens the other end of the pseudo-terminal, as a master does: for tests.
    pub fn connect(&self) -> io::Result<SerialStream> {
        let path = self.pseudo_terminal().unwrap_or(Path::new(&self.port));
        let port = self.at(&path.to_string_lossy());
        // A test has a master for each device of the line.
        #[cfg(unix)]
        let port = port.exclusive(false);
        let stream = SerialStream::open(&port)?;
        stream.clear(ClearBuffer::Input)?;
        Ok(stream)
    }
}

/// Such as `/dev/ttyUSB0 19200 8E1`.
impl fmt::Display for Serial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parity = match self.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        };
        let stop_bits = self.stop_bits();
        write!(f, "{} {} 8{parity}{stop_bits}", self.port, self.baud)
    }
}

/// A serial line that is open.
#[derive(Debug)]
pub struct Line {
    serial: Serial,
    port: SerialStream,
    pseudo: Option<Pseudo>,
}

impl Line {
    /// Opens the port of `serial`, or makes its pseudo-terminal.
    pub fn open(serial: &Serial) -> io::Result<Line> {
        let (port, pseudo) = match serial.pseudo_terminal() {
            None => (SerialStream::open(&serial.at(&serial.port))?, None),
            Some(link) => {
                let (port, pseudo) = Pseudo::open(link)?;
                (port, Some(pseudo))
            }
        };
        Ok(Line {
            serial: serial.clone(),
            port,
            pseudo,
        })
    }

    /// Serves `endpoints` on the line, until its port fails. Drop the future to stop.
    pub async fn serve(mut self, endpoints: Vec<Endpoint>) -> io::Result<()> {
        let silence = self.serial.silence();
        let character = self.pseudo.as_ref().map(|_| self.serial.character());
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
                Some(frame) = answers.recv() => self.say(&frame),
                _ = second.tick() => {
                    if let Some(pseudo) = &self.pseudo {
                        pseudo.unlock();
                    }
                }
            }
        }
    }

    /// Sends a frame. The port takes it at once, or not at all where nobody reads what it has.
    fn say(&mut self, frame: &[u8]) {
        match self.port.try_write(frame) {
            Ok(count) if count == frame.len() => {}
            other => tracing::debug!("{}: an answer was not sent: {other:?}", self.serial),
        }
    }
}

/// A request to a device, and whether it went to all of the line.
type Asked = (Vec<u8>, bool);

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

#[cfg(not(unix))]
mod pseudo {
    use std::{io, path::Path};

    use tokio_serial::SerialStream;

    #[derive(Debug)]
    pub(crate) struct Pseudo;

    impl Pseudo {
        pub(crate) fn open(_: &Path) -> io::Result<(SerialStream, Pseudo)> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "there are no pseudo-terminals on this system",
            ))
        }

        pub(crate) fn unlock(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serial(text: &str) -> Serial {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn what_is_left_out_is_as_the_specification_has_it() {
        let line = serial("port = \"/dev/ttyUSB0\"");
        assert_eq!(line.to_string(), "/dev/ttyUSB0 19200 8E1");
        let line = serial("port = \"COM3\"\nbaud = 9600\nparity = \"none\"");
        assert_eq!(line.to_string(), "COM3 9600 8N2");
        let line = serial("port = \"COM3\"\nparity = \"odd\"\nstop_bits = 2");
        assert_eq!(line.to_string(), "COM3 19200 8O2");

        assert!(line.check().is_ok());
        assert!(serial("port = \"a\"\nstop_bits = 3").check().is_err());
        assert!(serial("port = \"a\"\nbaud = 0").check().is_err());
        assert!(toml::from_str::<Serial>("port = \"a\"\nbits = 7").is_err());
    }

    #[test]
    fn a_character_has_eleven_bits_and_a_silence_three_and_a_half_characters() {
        let line = serial("port = \"a\"\nbaud = 1000");
        assert_eq!(line.character(), Duration::from_millis(11));
        assert_eq!(line.silence(), Duration::from_micros(38_500));
        let line = serial("port = \"a\"\nbaud = 1000\nparity = \"none\"\nstop_bits = 1");
        assert_eq!(line.character(), Duration::from_millis(10));
        let fast = serial("port = \"a\"\nbaud = 115200");
        assert_eq!(fast.silence(), Duration::from_micros(1750));
    }
}
