/// Where the servers listen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bind {
    /// At the addresses the site gives.
    AsConfigured,
    /// At free ports of 127.0.0.1, one for each address the site gives, and at a pseudo-terminal
    /// for each of its serial ports: for tests, which must not collide with what else runs.
    Ephemeral,
}
