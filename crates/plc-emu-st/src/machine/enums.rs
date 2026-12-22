/// What the `SINGLE` variable of a program's task says in a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The task has none: its interval alone counts.
    None,
    /// It is off: the program runs at the interval of its task, if that has one.
    Off,
    /// It came on since the scan before: the program runs.
    Rose,
    /// It is still on: the program waits.
    On,
}
