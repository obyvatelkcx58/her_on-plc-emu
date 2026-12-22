use std::io;

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "real-time settings are made on Linux only",
    )
}

pub fn pin(_: usize) -> io::Result<()> {
    Err(unsupported())
}

pub fn fifo(_: u8) -> io::Result<()> {
    Err(unsupported())
}

pub fn memlock_limit() -> io::Result<Option<u64>> {
    Err(unsupported())
}

pub fn lock_memory() -> io::Result<()> {
    Err(unsupported())
}
