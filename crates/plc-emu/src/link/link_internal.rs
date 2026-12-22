use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::{sleep, timeout},
};

use crate::link::{End, Hello, Joined, Shared, Welcome, Word, a_scan};

/// How long an end whose turn it is to speak waits for a scan to end.
pub const EVERY: Duration = Duration::from_millis(5);

/// How long an end waits for the other before it takes it for gone.
pub(super) const PATIENCE: Duration = Duration::from_secs(5);

/// How long a part waits before it tries to join again.
const RETRY: Duration = Duration::from_secs(1);

/// The main part's side: takes in the parts that join at `listener`, for as long as it runs.
pub(crate) async fn host(listener: TcpListener, site: Arc<Shared>) {
    let mut parts = JoinSet::new();
    loop {
        match listener.accept().await {
            Ok((stream, from)) => {
                parts.spawn(serve(stream, from, site.clone()));
            }
            Err(error) => {
                tracing::warn!("the link: {error}");
                sleep(RETRY).await;
            }
        }
        while parts.try_join_next().is_some() {}
    }
}

async fn serve(stream: TcpStream, from: SocketAddr, site: Arc<Shared>) {
    let greeted = async {
        let mut end = End::new(site.clone(), stream)?;
        let hello: Hello = end.receive().await?;
        if let Err(why) = site.admit(&hello, from.ip()) {
            end.send(&Welcome::Err(why.clone())).await?;
            bail!(why);
        }
        Ok((end, hello))
    };
    let (mut end, hello) = match greeted.await {
        Ok(greeted) => greeted,
        Err(error) => {
            tracing::warn!("the link: {from} turned away: {error:#}");
            return;
        }
    };
    let names = site.names(&hello.runs);
    let kept = (site.keeper.as_ref()).map(|keeper| keeper.of_others(&names));
    let names = names.join(", ");
    let say = |text: String| site.events.push("link", "part", text);
    say(format!("{names} joined from {from}"));
    let talk = async {
        end.send(&Welcome::Ok(kept)).await?;
        loop {
            let word: Word = end.receive().await?;
            end.hear(word.news, |place| !hello.runs.contains(&place));
            for event in word.events {
                site.events.add(event);
            }
            if let (Some(keeper), Some(kept)) = (&site.keeper, word.kept) {
                keeper.hear(kept);
            }
            a_scan(&mut end.scans, EVERY).await;
            let news = end.tell(|_| true);
            end.send(&news).await?;
        }
    };
    let gone: Result<()> = talk.await;
    site.dismiss(&hello);
    if let Err(error) = gone {
        say(format!("{names} gone: {error:#}"));
    }
}

/// Joins the main part at `address`, and has the site's values from it: tries until it is there
/// and takes this one. One that is about to `start` has from it what its devices kept, too.
pub(crate) async fn join(address: &str, site: &Arc<Shared>, start: bool) -> End {
    let mut said = String::new();
    loop {
        match try_join(address, site, start).await {
            Ok(end) => {
                let text = format!("joined the main part at {address}");
                site.events.push("link", "part", text);
                return end;
            }
            Err(error) => {
                let why = format!("{error:#}");
                if why != said {
                    tracing::warn!("waiting for the main part at {address}: {why}");
                    said = why;
                }
                sleep(RETRY).await;
            }
        }
    }
}

async fn try_join(address: &str, site: &Arc<Shared>, start: bool) -> Result<End> {
    let stream = timeout(PATIENCE, TcpStream::connect(address))
        .await
        .map_err(|_| anyhow!("no answer"))??;
    let mut end = End::new(site.clone(), stream)?;
    let hello = Hello {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        site: site.layout.clone(),
        runs: (0..site.devices.len())
            .filter(|&at| site.here[at])
            .collect(),
        http: site.http,
    };
    end.send(&hello).await?;
    let kept = (end.receive::<Welcome>().await?)
        .map_err(|why| anyhow!("it turned this one away: {why}"))?;
    if let Some(kept) = kept {
        if start {
            kept.restore(&mut site.runtime.lock().unwrap_or_else(|e| e.into_inner()));
        }
        end.kept = Some((kept, Instant::now()));
    }
    // Of the rest of the site, the main part has the first word.
    end.exchange(|place| site.here[place], false).await?;
    Ok(end)
}

/// The other side: keeps `end` and the main part at `address` up to date, and joins it again
/// when it is gone.
pub(crate) async fn follow(address: String, site: Arc<Shared>, end: Joined) {
    loop {
        let talk = async {
            loop {
                let mut end = end.lock().await;
                a_scan(&mut end.scans, EVERY).await;
                end.exchange(|_| true, false).await?;
            }
        };
        let gone: Result<()> = talk.await;
        if let Err(error) = gone {
            let text = format!("the main part at {address} is gone: {error:#}");
            site.events.push("link", "part", text);
        }
        let again = join(&address, &site, false).await;
        *end.lock().await = again;
    }
}

/// The last word of a part that has stopped its scans: the main part then has all it held.
pub(crate) async fn leave(end: &Joined) {
    // A main part that is gone hears nothing, and `follow` has said so.
    let _ = end.lock().await.exchange(|_| true, true).await;
}
