//! A site in a process of its own.

use std::{
    io::{BufRead as _, BufReader},
    net::SocketAddr,
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use serde_json::Value as Json;

use crate::{PATIENCE, ask};

/// A site that the program runs in a process of its own, killed if a test leaves it.
#[derive(Debug)]
pub struct Process {
    child: Child,
    /// Where its REST API listens.
    pub http: SocketAddr,
    printed: Option<JoinHandle<Vec<String>>>,
}

impl Process {
    /// Starts `program run site`, and waits until it says where its REST API listens.
    pub fn run(program: &Path, site: &Path) -> Process {
        let mut child = Command::new(program)
            .arg("run")
            .arg(site)
            .stdout(Stdio::piped())
            .spawn()
            .expect("the program");
        let told = BufReader::new(child.stdout.take().expect("what it prints"));
        let (found, address) = mpsc::channel();
        // Reads on to the end: a program whose output nobody takes would stop at it.
        let printed = std::thread::spawn(move || {
            let mut lines = Vec::new();
            for line in told.lines().map_while(Result::ok) {
                println!("{line}");
                if let Some(at) = line.strip_prefix("REST API at http://") {
                    let _ = found.send(at.trim_end_matches("/api/devices").to_owned());
                }
                lines.push(line);
            }
            lines
        });
        let Ok(http) = address.recv_timeout(PATIENCE) else {
            let _ = child.kill();
            panic!("{} does not run", site.display());
        };
        Process {
            child,
            http: http.parse().expect("an address"),
            printed: Some(printed),
        }
    }

    /// Where the device `name` answers Modbus TCP.
    pub fn address(&self, name: &str) -> SocketAddr {
        let path = format!("/api/devices/{name}");
        let (status, device) = ask(self.http, "GET", &path, &Json::Null);
        assert_eq!(status, 200, "{device}");
        let address = device["address"].as_str().expect("an address");
        address.parse().expect("an address")
    }

    /// Tells it to stop as `docker stop` and a service manager do, and waits until it has, in
    /// order: the lines it printed.
    pub fn stop(mut self) -> Vec<String> {
        let process = self.child.id().to_string();
        let sent = Command::new("kill").args(["-s", "TERM", &process]).status();
        assert!(sent.expect("kill").success(), "no signal");
        let begun = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("a process") {
                break status;
            }
            assert!(begun.elapsed() < PATIENCE, "it does not stop");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(status.success(), "{status}");
        let printed = self.printed.take().expect("what it printed");
        printed.join().expect("its lines")
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
