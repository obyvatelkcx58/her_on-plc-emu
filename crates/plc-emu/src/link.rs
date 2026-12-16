//! A site in parts: several processes, on one host or on more, each running some of the devices
//! of one site. One thread scans a process's devices; a site that takes it longer than its
//! shortest cycle, or whose devices are to run on hosts of their own, is run in parts:
//!
//! ```bash
//! plc-emu run site.toml --only station --link 0.0.0.0:7084       # the main part
//! plc-emu run site.toml --only pump,vent --join 10.0.0.1:7084    # another one
//! ```
//!
//! The site, its maps and its programs stay as they are, and without these options one process
//! runs all of it. Every part reads the same site file. It runs the programs of its own devices
//! and puts them on the network; the main part, which the others join, runs the world too. Of the
//! rest of the site a part holds the values: the devices' and the world's global variables, so a
//! program finds `PUMP_1.speed` as if the pump ran beside it. A change is in the next part within
//! [`EVERY`] and the time the network takes; between two parts that joined it goes through the
//! main one, and takes twice that.
//!
//! - Each part scans on a clock of its own: two devices may act on a change from another part a
//!   scan apart, where in one process they do in the same cycle.
//! - A value that two parts changed at the same moment is, of a device, what the part that runs
//!   the device made it; of the world, what the main part did.
//! - A part that joins waits for the main one, and starts to scan and to answer with the values
//!   it got from it. A part that goes leaves the values it had, and may come back at any time:
//!   its devices then bring their values, and it takes the rest from the main part. The event log
//!   says who came and who went.
//! - Values can be set at any part. What else the REST API does to a device (stop, restart,
//!   force, disturb it, set a variable of its programs) is done at the part that runs it, and
//!   the world's variables are set at the main part; any other part refuses.
//! - The parts run the same version of the emulator, from the same files: one that does not fit
//!   is turned away, and both say why.
//! - The link has no password, as the REST API has none: keep it on a network you trust.
//!
//! On the wire a message is a line of JSON. The part that joins says what site it has and what
//! it runs (`Hello`), and the main part answers `null`, or why not. From then on the two take
//! turns, the one that joined first, to say what changed since the last time (`News`).

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use plc_emu_core::{Area, Device, EventLog};
use plc_emu_st::Value;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufStream},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::{sleep, timeout},
};

use crate::runtime::Runtime;

/// How long a part that joined waits between two exchanges.
pub const EVERY: Duration = Duration::from_millis(20);

/// How long an end waits for the other before it takes it for gone.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long a part waits before it tries to join again.
const RETRY: Duration = Duration::from_secs(1);

/// How a process that runs a part of a site meets those that run the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// It is the main part, and the others join it at this address.
    Listen(SocketAddr),
    /// It joins the main part at this address, such as `10.0.0.1:7084`.
    Join(String),
}

/// A value on its way: a number as its bits, so that it arrives as it left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Cell {
    Bits(u64),
    Text(String),
}

impl Cell {
    fn of(value: &Value) -> Cell {
        match value {
            Value::Bool(flag) => Cell::Bits(u64::from(*flag)),
            Value::Int(n) | Value::Time(n) | Value::Date(n) | Value::Tod(n) | Value::Dt(n) => {
                Cell::Bits(*n as u64)
            }
            Value::Real(x) => Cell::Bits(x.to_bits()),
            Value::Str(text) => Cell::Text(text.clone()),
            // Never: they come an element and a member at a time.
            Value::Array(_) | Value::Record(_) => Cell::Bits(0),
        }
    }

    /// The value, of the kind `like` is.
    fn value(&self, like: &Value) -> Option<Value> {
        Some(match (self, like) {
            (Cell::Bits(bits), Value::Bool(_)) => Value::Bool(*bits != 0),
            (Cell::Bits(bits), Value::Int(_)) => Value::Int(*bits as i64),
            (Cell::Bits(bits), Value::Time(_)) => Value::Time(*bits as i64),
            (Cell::Bits(bits), Value::Date(_)) => Value::Date(*bits as i64),
            (Cell::Bits(bits), Value::Tod(_)) => Value::Tod(*bits as i64),
            (Cell::Bits(bits), Value::Dt(_)) => Value::Dt(*bits as i64),
            (Cell::Bits(bits), Value::Real(_)) => Value::Real(f64::from_bits(*bits)),
            (Cell::Text(text), Value::Str(_)) => Value::Str(text.clone()),
            _ => return None,
        })
    }
}

/// Cells that changed: where each run of them starts, and what it holds.
type Runs = Vec<(usize, Vec<Cell>)>;

/// What changed in each place of the site: a device, by its number, or the world, after the last.
type News = Vec<(usize, Runs)>;

/// What of `now` the other end, which has `seen`, does not have yet; it then has it. All of it
/// the first time.
fn fresh(now: &[Cell], seen: &mut Vec<Cell>) -> Runs {
    let mut runs: Runs = Vec::new();
    for (at, cell) in now.iter().enumerate() {
        if seen.get(at) == Some(cell) {
            continue;
        }
        match runs.last_mut() {
            Some((first, cells)) if *first + cells.len() == at => cells.push(cell.clone()),
            _ => runs.push((at, vec![cell.clone()])),
        }
    }
    if !runs.is_empty() {
        *seen = now.to_vec();
    }
    runs
}

/// Takes what changed at the other end into `now`, and into `seen`, what that end has. A cell
/// that changed here as well stays as it is if `ours` is the word that counts: the other end
/// hears it next. Says which cells of `now` changed.
fn take(runs: Runs, now: &mut [Cell], seen: &mut Vec<Cell>, ours: bool) -> Vec<usize> {
    if seen.is_empty() {
        *seen = now.to_vec();
    }
    let mut taken = Vec::new();
    for (first, cells) in runs {
        for (at, cell) in (first..).zip(cells) {
            let (Some(mine), Some(theirs)) = (now.get_mut(at), seen.get_mut(at)) else {
                break;
            };
            let stays = ours && mine != theirs;
            if !stays && *mine != cell {
                *mine = cell.clone();
                taken.push(at);
            }
            *theirs = cell;
        }
    }
    taken
}

/// What a part says when it joins.
#[derive(Debug, Serialize, Deserialize)]
struct Hello {
    version: String,
    site: Layout,
    /// The devices it runs, by their numbers.
    runs: Vec<usize>,
}

/// What two parts must agree on to understand each other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Layout {
    /// Every device: its name, and the registers of its values.
    devices: Vec<(String, Vec<Atom>)>,
    /// The world's variables: the name and the kind of each.
    world: Vec<String>,
}

/// Registers that change as one, so that no end sees half a number: an area, the first of them,
/// and how many, 4 at most. A longer text takes several.
type Atom = (Area, u16, u16);

fn atoms(device: &Device) -> Vec<Atom> {
    device
        .tags()
        .iter()
        .filter(|tag| tag.bits.is_none())
        .flat_map(|tag| {
            (0..tag.registers())
                .step_by(4)
                .map(|at| (tag.area, tag.register + at, (tag.registers() - at).min(4)))
        })
        .collect()
}

/// The site as a part of it holds it: what it shares with the others.
#[derive(Debug)]
pub(crate) struct Shared {
    runtime: Arc<Mutex<Runtime>>,
    events: Arc<EventLog>,
    devices: Vec<Arc<Device>>,
    layout: Layout,
    /// Which places a part runs that is here or has joined.
    run: Mutex<Vec<bool>>,
    /// Which run here.
    here: Vec<bool>,
}

impl Shared {
    pub(crate) fn new(runtime: &Arc<Mutex<Runtime>>) -> Shared {
        let held = runtime.lock().unwrap_or_else(|e| e.into_inner());
        let devices: Vec<Arc<Device>> = held.stations.iter().map(|s| s.device.clone()).collect();
        let places = (0..devices.len()).map(Some).chain([None]);
        let here: Vec<bool> = places.map(|at| held.runs_here(at)).collect();
        Shared {
            runtime: runtime.clone(),
            events: held.events.clone(),
            layout: Layout {
                devices: devices
                    .iter()
                    .map(|device| (device.name().to_owned(), atoms(device)))
                    .collect(),
                world: held
                    .world_globals()
                    .iter()
                    .map(|(name, value)| format!("{name}, {}", value.kind()))
                    .collect(),
            },
            devices,
            run: Mutex::new(here.clone()),
            here,
        }
    }

    /// Holds a place still, gives `change` its cells, and puts back those it says it changed.
    fn hold(&self, place: usize, change: impl FnOnce(&mut [Cell]) -> Vec<usize>) {
        if let Some(device) = self.devices.get(place) {
            let atoms = &self.layout.devices[place].1;
            let mut image = device.image();
            let mut now: Vec<Cell> = atoms
                .iter()
                .map(|&(area, first, count)| {
                    Cell::Bits((0..count).fold(0, |bits, at| {
                        bits << 16 | u64::from(image.word(area, first + at))
                    }))
                })
                .collect();
            for at in change(&mut now) {
                let (area, first, count) = atoms[at];
                if let Cell::Bits(bits) = now[at] {
                    let words = [bits >> 48, bits >> 32, bits >> 16, bits].map(|word| word as u16);
                    image.set_words(area, first, &words[4 - usize::from(count)..]);
                }
            }
        } else {
            let mut runtime = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            let held = runtime.world_globals();
            let mut now: Vec<Cell> = held.iter().map(|(_, value)| Cell::of(value)).collect();
            for at in change(&mut now) {
                let (name, like) = &held[at];
                if let Some(value) = now[at].value(like)
                    && let Err(error) = runtime.poke(None, name, value)
                {
                    tracing::warn!("the link: {error}");
                }
            }
        }
    }

    /// Takes in the part that says `hello`, or says why not.
    fn admit(&self, hello: &Hello) -> Result<(), String> {
        let version = env!("CARGO_PKG_VERSION");
        if hello.version != version {
            return Err(format!(
                "it runs version {} of the emulator, and the main part {version}",
                hello.version
            ));
        }
        if hello.site != self.layout {
            let other = (hello.site.devices.iter().zip(&self.layout.devices))
                .find(|(theirs, ours)| theirs != ours)
                .map_or(
                    "the world or the list of devices".to_owned(),
                    |(_, ours)| ours.0.clone(),
                );
            return Err(format!(
                "its site is not the main part's: they differ in {other}"
            ));
        }
        let mut run = self.run.lock().unwrap_or_else(|e| e.into_inner());
        for &place in &hello.runs {
            let device = self.devices.get(place).ok_or("it runs no device")?;
            if run[place] {
                return Err(format!("{} runs already", device.name()));
            }
        }
        for &place in &hello.runs {
            run[place] = true;
        }
        Ok(())
    }

    fn dismiss(&self, hello: &Hello) {
        let mut run = self.run.lock().unwrap_or_else(|e| e.into_inner());
        for &place in &hello.runs {
            run[place] = false;
        }
    }

    fn names(&self, places: &[usize]) -> String {
        let names: Vec<&str> = (places.iter().filter_map(|&at| self.devices.get(at)))
            .map(|device| device.name())
            .collect();
        names.join(", ")
    }
}

/// One end of a link.
#[derive(Debug)]
pub(crate) struct End {
    site: Arc<Shared>,
    wire: BufStream<TcpStream>,
    /// What the other end has of each place; nothing before the first exchange.
    seen: Vec<Vec<Cell>>,
}

impl End {
    fn new(site: Arc<Shared>, stream: TcpStream) -> Result<End> {
        stream.set_nodelay(true)?;
        Ok(End {
            seen: vec![Vec::new(); site.here.len()],
            wire: BufStream::new(stream),
            site,
        })
    }

    async fn send(&mut self, message: &impl Serialize) -> Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        let sent = async {
            self.wire.write_all(&line).await?;
            self.wire.flush().await
        };
        timeout(PATIENCE, sent)
            .await
            .map_err(|_| anyhow!("no answer"))??;
        Ok(())
    }

    async fn receive<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut line = Vec::new();
        let read = timeout(PATIENCE, self.wire.read_until(b'\n', &mut line))
            .await
            .map_err(|_| anyhow!("no answer"))??;
        if read == 0 {
            bail!("the connection is closed");
        }
        serde_json::from_slice(&line).context("not a part of a site")
    }

    /// What changed here, in the places `which` takes, since the other end last heard of them.
    fn tell(&mut self, which: impl Fn(usize) -> bool) -> News {
        let mut news = News::new();
        for (place, seen) in self.seen.iter_mut().enumerate() {
            if which(place) {
                self.site.hold(place, |now| {
                    let runs = fresh(now, seen);
                    if !runs.is_empty() {
                        news.push((place, runs));
                    }
                    Vec::new()
                });
            }
        }
        news
    }

    /// Takes what changed there; `ours` says in which places this end's word counts.
    fn hear(&mut self, news: News, ours: impl Fn(usize) -> bool) {
        for (place, runs) in news {
            if let Some(seen) = self.seen.get_mut(place) {
                self.site
                    .hold(place, |now| take(runs, now, seen, ours(place)));
            }
        }
    }

    /// One exchange of a part that joined: it tells what changed in the places `which` takes,
    /// and hears the main part.
    async fn exchange(&mut self, which: impl Fn(usize) -> bool) -> Result<()> {
        let news = self.tell(which);
        self.send(&news).await?;
        let news = self.receive().await?;
        // What changed here since it told is newer: the main part hears it next.
        self.hear(news, |_| true);
        Ok(())
    }
}

/// The main part's side: takes in the parts that join at `listener`, for as long as it runs.
pub(crate) async fn host(listener: TcpListener, site: Arc<Shared>) {
    let mut parts = JoinSet::new();
    loop {
        match listener.accept().await {
            Ok((stream, from)) => {
                parts.spawn(serve(stream, from, site.clone()));
            }
            Err(error) => {
                tracing::warn!("the link: {error}");
                sleep(RETRY).await;
            }
        }
        while parts.try_join_next().is_some() {}
    }
}

async fn serve(stream: TcpStream, from: SocketAddr, site: Arc<Shared>) {
    let greeted = async {
        let mut end = End::new(site.clone(), stream)?;
        let hello: Hello = end.receive().await?;
        if let Err(why) = site.admit(&hello) {
            end.send(&Some(&why)).await?;
            bail!(why);
        }
        Ok((end, hello))
    };
    let (mut end, hello) = match greeted.await {
        Ok(greeted) => greeted,
        Err(error) => {
            tracing::warn!("the link: {from} turned away: {error:#}");
            return;
        }
    };
    let names = site.names(&hello.runs);
    let say = |text: String| site.events.push("link", "part", text);
    say(format!("{names} joined from {from}"));
    let talk = async {
        end.send(&None::<String>).await?;
        loop {
            let news = end.receive().await?;
            end.hear(news, |place| !hello.runs.contains(&place));
            let news = end.tell(|_| true);
            end.send(&news).await?;
        }
    };
    let gone: Result<()> = talk.await;
    site.dismiss(&hello);
    if let Err(error) = gone {
        say(format!("{names} gone: {error:#}"));
    }
}

/// Joins the main part at `address`, and has the site's values from it: tries until it is there
/// and takes this one.
pub(crate) async fn join(address: &str, site: &Arc<Shared>) -> End {
    let mut said = String::new();
    loop {
        match try_join(address, site).await {
            Ok(end) => {
                let text = format!("joined the main part at {address}");
                site.events.push("link", "part", text);
                return end;
            }
            Err(error) => {
                let why = format!("{error:#}");
                if why != said {
                    tracing::warn!("waiting for the main part at {address}: {why}");
                    said = why;
                }
                sleep(RETRY).await;
            }
        }
    }
}

async fn try_join(address: &str, site: &Arc<Shared>) -> Result<End> {
    let stream = timeout(PATIENCE, TcpStream::connect(address))
        .await
        .map_err(|_| anyhow!("no answer"))??;
    let mut end = End::new(site.clone(), stream)?;
    let hello = Hello {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        site: site.layout.clone(),
        runs: (0..site.devices.len())
            .filter(|&at| site.here[at])
            .collect(),
    };
    end.send(&hello).await?;
    if let Some(why) = end.receive::<Option<String>>().await? {
        bail!("it turned this one away: {why}");
    }
    // Of the rest of the site, the main part has the first word.
    end.exchange(|place| site.here[place]).await?;
    Ok(end)
}

/// The other side: keeps `end` and the main part at `address` up to date, and joins it again
/// when it is gone.
pub(crate) async fn follow(address: String, site: Arc<Shared>, mut end: End) {
    loop {
        let talk = async {
            loop {
                sleep(EVERY).await;
                end.exchange(|_| true).await?;
            }
        };
        let gone: Result<()> = talk.await;
        if let Err(error) = gone {
            let text = format!("the main part at {address} is gone: {error:#}");
            site.events.push("link", "part", text);
        }
        end = join(&address, &site).await;
    }
}

#[cfg(test)]
mod tests {
    use plc_emu_core::Rng;

    use super::*;

    fn cells(numbers: &[u64]) -> Vec<Cell> {
        numbers.iter().copied().map(Cell::Bits).collect()
    }

    /// The main part, and one that joined, as [`End`] has them talk, over places of cells.
    struct Pair {
        main: Vec<Cell>,
        told_by_main: Vec<Cell>,
        part: Vec<Cell>,
        told_by_part: Vec<Cell>,
    }

    impl Pair {
        /// One exchange; `meanwhile` is what the part's programs do before the answer is there.
        fn exchange(&mut self, parts_own: bool, meanwhile: impl FnOnce(&mut [Cell])) {
            let news = fresh(&self.part, &mut self.told_by_part);
            meanwhile(&mut self.part);
            take(news, &mut self.main, &mut self.told_by_main, !parts_own);
            let news = fresh(&self.main, &mut self.told_by_main);
            take(news, &mut self.part, &mut self.told_by_part, true);
        }
    }

    #[test]
    fn only_what_changed_goes_over() {
        let mut seen = Vec::new();
        let now = cells(&[1, 2, 3, 4, 5]);
        assert_eq!(fresh(&now, &mut seen), vec![(0, now.clone())]);
        assert!(fresh(&now, &mut seen).is_empty());
        let now = cells(&[1, 20, 30, 4, 50]);
        assert_eq!(
            fresh(&now, &mut seen),
            vec![(1, cells(&[20, 30])), (4, cells(&[50]))]
        );
        assert_eq!(seen, now);
        // What lies past the end of a place is not taken, and nothing fails.
        let mut held = cells(&[0, 0]);
        let taken = take(
            vec![(1, cells(&[7, 8]))],
            &mut held,
            &mut cells(&[0, 0]),
            false,
        );
        assert_eq!((held, taken), (cells(&[0, 7]), vec![1]));
    }

    #[test]
    fn a_value_both_changed_is_the_one_whose_word_counts() {
        for (parts_own, kept) in [(true, 2), (false, 3)] {
            let mut pair = Pair {
                main: cells(&[3]),
                told_by_main: cells(&[1]),
                part: cells(&[2]),
                told_by_part: cells(&[1]),
            };
            pair.exchange(parts_own, |_| {});
            assert_eq!((&pair.main, &pair.part), (&cells(&[kept]), &cells(&[kept])));
        }
    }

    #[test]
    fn both_ends_settle_on_the_same_values() {
        let mut rng = Rng::seeded(7);
        for round in 0..200 {
            let parts_own = round % 2 == 0;
            let mut pair = Pair {
                main: cells(&[0; 8]),
                told_by_main: cells(&[0; 8]),
                part: cells(&[0; 8]),
                told_by_part: cells(&[0; 8]),
            };
            let mut scribble = |held: &mut [Cell]| {
                for _ in 0..rng.next_u64() % 4 {
                    let at = (rng.next_u64() % held.len() as u64) as usize;
                    held[at] = Cell::Bits(rng.next_u64() % 5);
                }
            };
            for _ in 0..30 {
                scribble(&mut pair.main);
                scribble(&mut pair.part);
                pair.exchange(parts_own, &mut scribble);
            }
            // The programs rest: one exchange brings what is left over, one more its answer.
            pair.exchange(parts_own, |_| {});
            pair.exchange(parts_own, |_| {});
            assert_eq!(pair.main, pair.part, "round {round}");
            assert_eq!(pair.told_by_main, pair.told_by_part, "round {round}");
            assert!(fresh(&pair.main, &mut pair.told_by_main).is_empty());
        }
    }

    #[test]
    fn a_value_arrives_as_it_left() {
        let values = [
            Value::Bool(true),
            Value::Int(i64::MIN),
            Value::Real(0.1 + 0.2),
            Value::Real(-0.0),
            Value::Real(f64::INFINITY),
            Value::Time(-5),
            Value::Date(86_400_000),
            Value::Tod(1),
            Value::Dt(1_765_000_000_000),
            Value::Str("T#5s, as text".into()),
        ];
        for value in values {
            let wire = serde_json::to_string(&Cell::of(&value)).unwrap();
            let cell: Cell = serde_json::from_str(&wire).unwrap();
            assert_eq!(cell.value(&value), Some(value.clone()), "{wire}");
        }
        let nan = Cell::of(&Value::Real(f64::NAN));
        assert!(matches!(nan.value(&Value::Real(0.0)), Some(Value::Real(x)) if x.is_nan()));
        assert_eq!(nan.value(&Value::Str(String::new())), None);
    }
}
