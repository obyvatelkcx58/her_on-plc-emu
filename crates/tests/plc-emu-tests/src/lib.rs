//! What the tests of the emulator as a whole share: the site they run, its REST API, and the
//! program that runs it in a process of its own.
//!
//! The tests are in crates of their own: `plc-emu-tests-smoke` tries the program,
//! `plc-emu-tests-integration` asks a site in the process of the test through each of its
//! interfaces, and `plc-emu-tests-e2e` asks a site in a process of its own with a Modbus master
//! that shares no code with the emulator.

use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value as Json;

#[cfg(unix)]
mod process;

#[cfg(unix)]
pub use process::Process;

/// Long enough for a host that has much else to do.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// A copy of the site of the tests, the folder `site` of this crate, in a folder of its own, which
/// goes when the test leaves it.
#[derive(Debug)]
pub struct TestSite {
    folder: PathBuf,
}

impl TestSite {
    /// A copy for the test `name`.
    pub fn copy(name: &str) -> TestSite {
        let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("site");
        let folder = format!("plc-emu-tests-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        for file in std::fs::read_dir(files).expect("the site of the tests") {
            let file = file.expect("a file of the site").path();
            let copy = folder.join(file.file_name().expect("its name"));
            std::fs::copy(file, copy).expect("a copy");
        }
        TestSite { folder }
    }

    /// Its file `name`: `site.toml`, or `line`, the serial line of the site while it runs.
    pub fn file(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }
}

impl Drop for TestSite {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// What the REST API at `http` answers: its status, and JSON or a text.
pub fn ask(http: SocketAddr, method: &str, path: &str, body: &Json) -> (u16, Json) {
    let body = match body {
        Json::Null => String::new(),
        body => body.to_string(),
    };
    let request = format!(
        "{method} {path} HTTP/1.0\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(http).expect("the REST API");
    let timed = stream.set_read_timeout(Some(PATIENCE));
    timed.expect("a time to wait");
    stream.write_all(request.as_bytes()).expect("a request");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("an answer");
    let (head, body) = answer.split_once("\r\n\r\n").expect("an answer");
    let status = head.split(' ').nth(1).and_then(|code| code.parse().ok());
    let body = serde_json::from_str(body).unwrap_or_else(|_| Json::String(body.to_owned()));
    (status.expect("a status"), body)
}
