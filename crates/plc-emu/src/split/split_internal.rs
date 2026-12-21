//! The parts of a site, started by one process: for a site whose scans take one thread longer
//! than its shortest cycle, on a host that has more than one CPU.
//!
//! ```bash
//! plc-emu run site.toml --split pump,vent
//! ```
//!
//! This process runs the world and the devices that no `--split` names, and starts itself once
//! more for those of each. They are [parts of the site](crate::link), linked over the loopback
//! interface, and whoever uses the site sees one: every device answers at the address the site
//! gives it, the REST API of the main part answers for all of them, and its log has what happened
//! to each.
//!
//! - The site starts as one: nothing scans or answers in the main part until every other is there.
//!   One that cannot start ends them all.
//! - A part that ends on its way is started again after a second. Its devices were off for that
//!   long: they start as after a power cut, from what they keep ([`crate::retain`]).
//! - On the order to stop, the other parts go first and the main one last, with the values that
//!   all of them held. A part also goes when the main one is gone, whatever ended that.
//! - `--cpu N` gives the thread that scans the main part the CPU `N`, and those of the others the
//!   next ones, in the order of their `--split`. The other settings for real time are the same for
//!   all.

use std::{net::SocketAddr, process::Stdio, sync::Arc, time::Duration};

use anyhow::{Context as _, Result, bail};
use plc_emu_core::EventLog;
use tokio::{
    process::{Child, ChildStdin, Command},
    sync::watch,
    task::JoinSet,
    time::{sleep, timeout},
};

use crate::{
    launch::Realtime,
    link::{self, Shared},
    site::Site,
};

/// How long a part has to stop in before it is killed.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long a part that ended is off before it starts again.
const RETRY: Duration = Duration::from_secs(1);

/// The parts of a site that its main part started. Dropping it kills them.
#[derive(Debug)]
pub(crate) struct Parts {
    stop: watch::Sender<bool>,
    minders: JoinSet<()>,
}

impl Parts {
    /// Starts a process for the devices that each of `parts` names, which joins the main part at
    /// `address`, and waits until all of them have.
    pub(crate) async fn start(
        parts: &[Vec<String>],
        address: SocketAddr,
        main: &Shared,
        site: &Site,
        realtime: &Realtime,
        events: &Arc<EventLog>,
    ) -> Result<Parts> {
        let mut started = Vec::new();
        for (number, names) in (1..).zip(parts) {
            let names = names.join(",");
            let command = command(&names, number, address, site, realtime)?;
            started.push(Part::start(names, command, events.clone())?);
        }
        while !main.complete() {
            for part in &mut started {
                if let Some(status) = part.child.try_wait()? {
                    bail!("the part with {} did not start: {status}", part.names);
                }
            }
            sleep(link::EVERY).await;
        }
        let (stop, heard) = watch::channel(false);
        let mut minders = JoinSet::new();
        for part in started {
            minders.spawn(part.mind(heard.clone()));
        }
        Ok(Parts { stop, minders })
    }

    /// Stops them, and waits until they are gone.
    pub(crate) async fn stop(mut self) {
        let _ = self.stop.send(true);
        while self.minders.join_next().await.is_some() {}
    }
}

/// What starts this program again for the devices `names`, the `number`th part after the main one.
fn command(
    names: &str,
    number: usize,
    address: SocketAddr,
    site: &Site,
    realtime: &Realtime,
) -> Result<Command> {
    let mut command = Command::new(std::env::current_exe().context("finding this program")?);
    command
        .arg("run")
        .arg(&site.path)
        .arg(format!("--only={names}"))
        .arg(format!("--join={address}"))
        .arg("--child")
        .stdin(Stdio::piped())
        .kill_on_drop(true);
    if site.http.is_some() {
        command.arg("--http=127.0.0.1:0");
    }
    if let Some(cpu) = realtime.cpu {
        command.arg(format!("--cpu={}", cpu + number));
    }
    if let Some(priority) = realtime.priority {
        command.arg(format!("--priority={priority}"));
    }
    if !realtime.spin.is_zero() {
        command.arg(format!("--spin={}ns", realtime.spin.as_nanos()));
    }
    if realtime.lock_memory {
        command.arg("--lock-memory");
    }
    // The Ctrl-C of a terminal is for the main part, which then stops the others.
    #[cfg(unix)]
    command.process_group(0);
    Ok(command)
}

/// A part of the site in a process of its own.
#[derive(Debug)]
struct Part {
    names: String,
    command: Command,
    child: Child,
    /// The child's standard input: it stops when that closes.
    lead: Option<ChildStdin>,
    events: Arc<EventLog>,
}

impl Part {
    fn start(names: String, mut command: Command, events: Arc<EventLog>) -> Result<Part> {
        let child = command
            .spawn()
            .with_context(|| format!("starting a process for {names}"))?;
        let mut part = Part {
            names,
            command,
            child,
            lead: None,
            events,
        };
        part.started();
        Ok(part)
    }

    fn started(&mut self) {
        self.lead = self.child.stdin.take();
        let id = self.child.id().unwrap_or_default();
        self.say(&format!("is process {id}"));
    }

    fn say(&self, what: &str) {
        let text = format!("the part with {} {what}", self.names);
        self.events.push("link", "part", text);
    }

    /// Starts the part again whenever it ends, until `stop` says that it is to.
    async fn mind(mut self, mut stop: watch::Receiver<bool>) {
        loop {
            tokio::select! {
                ended = self.child.wait() => match ended {
                    Ok(status) => self.say(&format!("ended, {status}, and starts again")),
                    Err(error) => self.say(&format!("is lost: {error}")),
                },
                _ = stop.changed() => break,
            }
            loop {
                tokio::select! {
                    () = sleep(RETRY) => {}
                    _ = stop.changed() => return,
                }
                match self.command.spawn() {
                    Ok(child) => {
                        self.child = child;
                        self.started();
                        break;
                    }
                    Err(error) => self.say(&format!("does not start: {error}")),
                }
            }
        }
        self.lead = None;
        if timeout(PATIENCE, self.child.wait()).await.is_err() {
            self.say("does not stop, and is killed");
            let _ = self.child.kill().await;
        }
    }
}
