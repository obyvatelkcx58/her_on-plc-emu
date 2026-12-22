use std::io;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::*;

/// A pseudo-terminal, and a master at its other end.
fn line(name: &str) -> (Port, impl AsyncRead + AsyncWrite + Unpin) {
    let name = format!("plc-emu-serial-{}-{name}", std::process::id());
    let link = std::env::temp_dir().join(name);
    let port = Port::pseudo(&link).unwrap();
    let settings = Settings {
        baud: 19_200,
        parity: Parity::None,
        stop_bits: 1,
    };
    (port, connect(&link, &settings).unwrap())
}

#[tokio::test]
async fn bytes_go_as_they_are() {
    let (mut port, mut master) = line("bytes");
    let all: Vec<u8> = (0..=255).collect();
    assert_eq!(port.write(&all).await.unwrap(), all.len());
    let mut heard = vec![0; all.len()];
    master.read_exact(&mut heard).await.unwrap();
    assert_eq!(heard, all);

    master.write_all(&all).await.unwrap();
    let mut heard: Vec<u8> = Vec::new();
    let mut piece = [0; 100];
    while heard.len() < all.len() {
        let count = port.read(&mut piece).await.unwrap();
        heard.extend(&piece[..count]);
    }
    assert_eq!(heard, all);
}

#[tokio::test]
async fn a_port_that_nobody_reads_is_full_and_holds_up_nothing() {
    let (mut port, mut master) = line("full");
    let mut sent = 0;
    let full = loop {
        match port.write(&[0x55; 256]).await {
            Ok(count) => sent += count,
            Err(error) => break error,
        }
    };
    assert_eq!(full.kind(), io::ErrorKind::WouldBlock);
    assert!(sent >= 256, "{sent}");

    // Once it is read there is room again.
    master.read_exact(&mut vec![0; sent]).await.unwrap();
    assert_eq!(port.write(b"again").await.unwrap(), 5);
    let mut heard = [0; 5];
    master.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"again");
}
