//! What happened, for people: what a master wrote, what a program logged, faults injected.

use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Its number, counting up from 1: ask for what came after one with [`EventLog::since`].
    pub seq: u64,
    /// When, in seconds since the Unix epoch.
    pub at: f64,
    /// The device, or `site`.
    pub source: String,
    /// `write`, `program`, `fault`, `connection`, ...
    pub kind: String,
    /// What happened.
    pub text: String,
}

#[derive(Debug, Default)]
struct Inner {
    last: u64,
    events: VecDeque<Event>,
}

/// The last events, in order. Every event also goes to the log (`tracing`, at info).
#[derive(Debug)]
pub struct EventLog {
    inner: Mutex<Inner>,
    capacity: usize,
}

impl EventLog {
    /// A log that keeps the last `capacity` events.
    pub fn new(capacity: usize) -> EventLog {
        EventLog {
            inner: Mutex::default(),
            capacity: capacity.max(1),
        }
    }

    /// Records an event.
    pub fn push(&self, source: &str, kind: &str, text: impl Into<String>) {
        let text = text.into();
        tracing::info!(source, kind, "{text}");
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or_default();
        self.add(Event {
            seq: 0,
            at,
            source: source.to_owned(),
            kind: kind.to_owned(),
            text,
        });
    }

    /// Takes in an event of another log, as the next one of this: `tracing` has had it there.
    pub fn add(&self, event: Event) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.last += 1;
        let seq = inner.last;
        if inner.events.len() == self.capacity {
            inner.events.pop_front();
        }
        inner.events.push_back(Event { seq, ..event });
    }

    /// Up to `limit` of the newest events after number `seq`, oldest first.
    pub fn since(&self, seq: u64, limit: usize) -> Vec<Event> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let newer: Vec<&Event> = inner.events.iter().filter(|e| e.seq > seq).collect();
        let skip = newer.len().saturating_sub(limit);
        newer.into_iter().skip(skip).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest() {
        let log = EventLog::new(3);
        for n in 1..=5 {
            log.push("dev", "write", format!("event {n}"));
        }
        let all = log.since(0, 10);
        assert_eq!(all.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(log.since(4, 10).len(), 1);
        assert_eq!(log.since(0, 2)[0].seq, 4);
    }
}
