use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Context as _;
use axum::{
    body::{Body, to_bytes},
    extract::{RawPathParams, Request, State},
    http::{HeaderValue, Method, header::CONTENT_TYPE},
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    time::timeout,
};

use crate::api::{Answer, Api, bad};

/// How long the REST API of another part of the site may take to answer.
const PATIENCE: Duration = Duration::from_secs(5);

/// Asks the REST API at `address`, in HTTP/1.0: the end of the answer is that of the connection.
pub(super) async fn ask(
    address: SocketAddr,
    method: &Method,
    path: &str,
    content_type: Option<&HeaderValue>,
    body: &[u8],
) -> anyhow::Result<Answer> {
    let length = body.len();
    let mut request = format!("{method} {path} HTTP/1.0\r\ncontent-length: {length}\r\n");
    if let Some(kind) = content_type.and_then(|kind| kind.to_str().ok()) {
        request += &format!("content-type: {kind}\r\n");
    }
    request += "\r\n";
    let talk = async {
        let mut stream = TcpStream::connect(address).await?;
        stream.write_all(request.as_bytes()).await?;
        stream.write_all(body).await?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let mut answer = timeout(PATIENCE, talk).await.context("no answer")??;
    let end = (answer.windows(4).position(|four| four == b"\r\n\r\n")).context("half an answer")?;
    let body = answer.split_off(end + 4);
    let head = String::from_utf8_lossy(&answer);
    let mut lines = head.lines();
    let status = (lines.next())
        .and_then(|line| line.split(' ').nth(1)?.parse().ok())
        .context("not an answer of a REST API")?;
    let content_type = lines
        .filter_map(|line| line.split_once(": "))
        .find(|(name, _)| name.eq_ignore_ascii_case(CONTENT_TYPE.as_str()))
        .map(|(_, kind)| kind.to_owned());
    Ok(Answer {
        status,
        content_type: content_type.unwrap_or_default(),
        body,
    })
}

/// The longest body of a request that is passed on: as much as a handler takes.
const LONGEST: usize = 2 << 20;

/// Has the part of the site that runs a device answer what is asked of it. Where it cannot be
/// asked, the handler here does what it can.
pub(super) async fn pass_on(
    State(api): State<Arc<Api>>,
    params: RawPathParams,
    request: Request,
    next: Next,
) -> Response {
    let device =
        (params.iter().find(|(key, _)| *key == "name")).and_then(|(_, name)| api.find(name).ok());
    let part = device.and_then(|at| api.link.as_ref()?.rest_of(at));
    let Some(part) = part else {
        return next.run(request).await;
    };
    let (head, body) = request.into_parts();
    let body = match to_bytes(body, LONGEST).await {
        Ok(body) => body,
        Err(error) => return bad(error).into_response(),
    };
    let path = head.uri.path_and_query().map_or("/", |path| path.as_str());
    let kind = head.headers.get(CONTENT_TYPE);
    match ask(part, &head.method, path, kind, &body).await {
        Ok(answer) => {
            let kind = [(CONTENT_TYPE, answer.content_type)];
            (answer.status, kind, answer.body).into_response()
        }
        Err(error) => {
            tracing::warn!("the part of the site at {part}: {error:#}");
            next.run(Request::from_parts(head, Body::from(body))).await
        }
    }
}
