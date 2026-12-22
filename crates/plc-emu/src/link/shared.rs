use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicU64},
};

use anyhow::Result;
use plc_emu_core::{Device, EventLog};

use crate::{
    link::{Cell, Hello, Layout, atoms},
    retain::Keeper,
    runtime::Runtime,
};

/// The site as a part of it holds it: what it shares with the others.
#[derive(Debug)]
pub(crate) struct Shared {
    pub(super) runtime: Arc<Mutex<Runtime>>,
    pub(super) events: Arc<EventLog>,
    pub(super) devices: Vec<Arc<Device>>,
    pub(super) layout: Layout,
    /// Which places run here.
    pub(super) here: Vec<bool>,
    /// The others that run in a part that has joined, and where its REST API is.
    joined: Mutex<BTreeMap<usize, Option<SocketAddr>>>,
    /// What keeps the values of the site, if this is the main part of one that does.
    pub(super) keeper: Option<Arc<Keeper>>,
    /// Where the REST API of this part is.
    pub(super) http: Option<SocketAddr>,
    /// The last event of this part that the main one has heard of.
    pub(super) told: AtomicU64,
}

impl Shared {
    pub(crate) fn new(
        runtime: &Arc<Mutex<Runtime>>,
        keeper: Option<Arc<Keeper>>,
        http: Option<SocketAddr>,
    ) -> Shared {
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
            here,
            joined: Mutex::default(),
            keeper,
            http,
            told: AtomicU64::new(0),
        }
    }

    fn joined(&self) -> MutexGuard<'_, BTreeMap<usize, Option<SocketAddr>>> {
        self.joined.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether every part of the site is there.
    pub(crate) fn complete(&self) -> bool {
        let joined = self.joined();
        (self.here.iter().enumerate()).all(|(place, here)| *here || joined.contains_key(&place))
    }

    /// Where the REST API is of the part that has joined with a device.
    pub(crate) fn rest_of(&self, device: usize) -> Option<SocketAddr> {
        self.joined().get(&device).copied().flatten()
    }

    /// Where the REST APIs are of the parts that have joined.
    pub(crate) fn rests(&self) -> BTreeSet<SocketAddr> {
        self.joined().values().copied().flatten().collect()
    }

    /// How many times the memory of the device at `place` has changed; the world's is not counted.
    pub(super) fn changes(&self, place: usize) -> Option<u64> {
        Some(self.devices.get(place)?.image().changes())
    }

    /// Holds a place still, gives `change` its cells, and puts back those it says it changed.
    pub(super) fn hold(&self, place: usize, change: impl FnOnce(&mut [Cell]) -> Vec<usize>) {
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

    /// Takes in the part at `from` that says `hello`, or says why not.
    pub(super) fn admit(&self, hello: &Hello, from: IpAddr) -> Result<(), String> {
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
        let mut joined = self.joined();
        for &place in &hello.runs {
            let device = self.devices.get(place).ok_or("it runs no device")?;
            if self.here[place] || joined.contains_key(&place) {
                return Err(format!("{} runs already", device.name()));
            }
        }
        let http = hello.http.and_then(|at| reach(at, from));
        joined.extend(hello.runs.iter().map(|&place| (place, http)));
        Ok(())
    }

    pub(super) fn dismiss(&self, hello: &Hello) {
        let mut joined = self.joined();
        for place in &hello.runs {
            joined.remove(place);
        }
    }

    pub(super) fn names(&self, places: &[usize]) -> Vec<&str> {
        (places.iter().filter_map(|&at| self.devices.get(at)))
            .map(|device| device.name())
            .collect()
    }
}

/// Where this part finds what one at `from` has at its address `at`: nowhere if it keeps that to
/// its own host, and this is another.
pub(super) fn reach(at: SocketAddr, from: IpAddr) -> Option<SocketAddr> {
    let from = from.to_canonical();
    if at.ip().is_unspecified() {
        return Some(SocketAddr::new(from, at.port()));
    }
    (!at.ip().is_loopback() || from.is_loopback()).then_some(at)
}
