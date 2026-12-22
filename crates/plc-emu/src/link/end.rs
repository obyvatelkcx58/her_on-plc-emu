use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail};
use plc_emu_core::Device;
use serde::{Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufStream},
    net::TcpStream,
    sync::watch,
    time::timeout,
};

use crate::{
    link::{Atom, Cell, News, PATIENCE, Runs, Shared, Word},
    retain::{self, Kept},
};

/// What of `now` the other end, which has `seen`, does not have yet; it then has it. All of it
/// the first time.
pub(super) fn fresh(now: &[Cell], seen: &mut Vec<Cell>) -> Runs {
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
pub(super) fn take(runs: Runs, now: &mut [Cell], seen: &mut Vec<Cell>, ours: bool) -> Vec<usize> {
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

pub(super) fn atoms(device: &Device) -> Vec<Atom> {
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

/// Waits until a scan has ended since the last time, for as long as `at_most`.
pub(super) async fn a_scan(scans: &mut watch::Receiver<u64>, at_most: Duration) {
    let _ = timeout(at_most, scans.changed()).await;
}

/// One end of a link.
#[derive(Debug)]
pub(crate) struct End {
    site: Arc<Shared>,
    wire: BufStream<TcpStream>,
    /// What the other end has of each place; nothing before the first exchange.
    seen: Vec<Vec<Cell>>,
    /// [`Shared::changes`] of each place when this end last looked for what to tell.
    looked: Vec<Option<u64>>,
    /// Changes when something has scanned here.
    pub(super) scans: watch::Receiver<u64>,
    /// What the main part keeps of this one, if the site keeps values, and when this part last
    /// looked whether it still holds that.
    pub(super) kept: Option<(Kept, Instant)>,
}

impl End {
    pub(super) fn new(site: Arc<Shared>, stream: TcpStream) -> Result<End> {
        stream.set_nodelay(true)?;
        let scans = site
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .scanned();
        Ok(End {
            seen: vec![Vec::new(); site.here.len()],
            looked: vec![None; site.here.len()],
            scans,
            wire: BufStream::new(stream),
            site,
            kept: None,
        })
    }

    pub(super) async fn send(&mut self, message: &impl Serialize) -> Result<()> {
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

    pub(super) async fn receive<T: DeserializeOwned>(&mut self) -> Result<T> {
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
    pub(super) fn tell(&mut self, which: impl Fn(usize) -> bool) -> News {
        let mut news = News::new();
        for (place, seen) in self.seen.iter_mut().enumerate() {
            if !which(place) {
                continue;
            }
            // Counted before the cells are read: one that changes in between is told the next time.
            let changes = self.site.changes(place);
            if changes.is_some() && changes == self.looked[place] {
                continue;
            }
            self.looked[place] = changes;
            self.site.hold(place, |now| {
                let runs = fresh(now, seen);
                if !runs.is_empty() {
                    news.push((place, runs));
                }
                Vec::new()
            });
        }
        news
    }

    /// Takes what changed there; `ours` says in which places this end's word counts.
    pub(super) fn hear(&mut self, news: News, ours: impl Fn(usize) -> bool) {
        for (place, runs) in news {
            if let Some(seen) = self.seen.get_mut(place) {
                self.site
                    .hold(place, |now| take(runs, now, seen, ours(place)));
            }
        }
    }

    /// What this part's devices keep, if the main part does not have it yet: looked at once a
    /// second, and for the `last` word.
    fn keeps(&mut self, last: bool) -> Option<Kept> {
        let (theirs, looked) = self.kept.as_mut()?;
        if !last && looked.elapsed() < retain::EVERY {
            return None;
        }
        *looked = Instant::now();
        let now = Kept::of(&self.site.runtime.lock().unwrap_or_else(|e| e.into_inner()));
        if now == *theirs {
            return None;
        }
        theirs.clone_from(&now);
        Some(now)
    }

    /// One exchange of a part that joined: it tells what changed in the places `which` takes and
    /// what happened, and hears the main part.
    pub(super) async fn exchange(
        &mut self,
        which: impl Fn(usize) -> bool,
        last: bool,
    ) -> Result<()> {
        let told = self.site.told.load(Ordering::Relaxed);
        let mut events = self.site.events.since(told, usize::MAX);
        let newest = events.last().map_or(told, |event| event.seq);
        // Of the link, the main part has a word of its own.
        events.retain(|event| event.source != "link");
        let word = Word {
            news: self.tell(which),
            events,
            kept: self.keeps(last),
        };
        self.send(&word).await?;
        let news = self.receive().await?;
        self.site.told.store(newest, Ordering::Relaxed);
        // What changed here since it told is newer: the main part hears it next.
        self.hear(news, |_| true);
        Ok(())
    }
}
