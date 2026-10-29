//! The file server: `GET /ping` and `GET /download/<%3C path %3E>` (the
//! path url-encoded in angle brackets), plain HTTP/1.1 on its own port.
//! A file goes out only to a player that was trusted, and only if the
//! backend says the path belongs to the library.

use std::convert::Infallible;
use std::io::SeekFrom;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hyper::body::{Body, Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncSeekExt, ReadBuf};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

use crate::{Backend, Trusted};

/// Like Engine DJ's file server, an idle connection is closed after 5 s
/// (it announces `Keep-Alive: timeout=5`): a player's HTTP client then opens
/// a new one for the next request, as it did in the captures.
const IDLE: Duration = Duration::from_secs(5);

/// Counts the requests being answered on a connection and when the last one
/// was done; dropped with the response body.
pub struct Busy {
    inflight: Arc<AtomicUsize>,
    last: Arc<Mutex<Instant>>,
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.inflight.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut last) = self.last.lock() {
            *last = Instant::now();
        }
    }
}

pub async fn run<B: Backend>(listener: TcpListener, backend: Arc<B>, trusted: Trusted) {
    let mut connections = JoinSet::new();
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            return;
        };
        // An IPv4 player on a dual-stack socket shows as an IPv6-mapped address.
        let peer_ip = peer.ip().to_canonical();
        let (backend, trusted) = (backend.clone(), trusted.clone());
        connections.spawn(async move {
            let inflight = Arc::new(AtomicUsize::new(0));
            let last = Arc::new(Mutex::new(Instant::now()));
            let (count, when) = (inflight.clone(), last.clone());
            let service = service_fn(move |request| {
                let (backend, trusted) = (backend.clone(), trusted.clone());
                count.fetch_add(1, Ordering::SeqCst);
                let busy = Busy {
                    inflight: count.clone(),
                    last: when.clone(),
                };
                async move {
                    Ok::<_, Infallible>(handle(backend, trusted, peer_ip, request, busy).await)
                }
            });
            // Header names as Engine DJ writes them ("Content-Length"): a
            // player's small HTTP client may not be case-insensitive.
            let connection = http1::Builder::new()
                .title_case_headers(true)
                .serve_connection(TokioIo::new(stream), service);
            tokio::pin!(connection);
            let mut closing = false;
            loop {
                tokio::select! {
                    result = connection.as_mut() => {
                        if let Err(e) = result {
                            log::debug!("remote library: file connection from {peer} ended: {e}");
                        }
                        break;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(500)), if !closing => {
                        let idle = last.lock().map(|l| l.elapsed() >= IDLE).unwrap_or(true);
                        if inflight.load(Ordering::SeqCst) == 0 && idle {
                            connection.as_mut().graceful_shutdown();
                            closing = true;
                        }
                    }
                }
            }
        });
    }
}

/// A response body: empty, or a file (the rest of it from where it was seeked to).
pub enum FileBody {
    Empty(#[allow(dead_code)] Busy),
    File {
        file: File,
        left: u64,
        buf: Box<[u8; 64 * 1024]>,
        /// Counts as a request in progress until the body is dropped.
        #[allow(dead_code)]
        busy: Busy,
    },
}

impl Body for FileBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        let FileBody::File {
            file, left, buf, ..
        } = &mut *self
        else {
            return Poll::Ready(None);
        };
        if *left == 0 {
            return Poll::Ready(None);
        }
        let want = (*left).min(buf.len() as u64) as usize;
        let mut read = ReadBuf::new(&mut buf[..want]);
        match Pin::new(file).poll_read(cx, &mut read) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(e)) => Poll::Ready(Some(Err(e))),
            Poll::Ready(Ok(())) => {
                let got = read.filled().len();
                if got == 0 {
                    return Poll::Ready(None); // the file is shorter than it was
                }
                *left -= got as u64;
                Poll::Ready(Some(Ok(Frame::data(Bytes::copy_from_slice(read.filled())))))
            }
        }
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        match self {
            FileBody::Empty(_) => hyper::body::SizeHint::with_exact(0),
            FileBody::File { left, .. } => hyper::body::SizeHint::with_exact(*left),
        }
    }
}

fn status(code: StatusCode, busy: Busy) -> Response<FileBody> {
    let mut response = Response::new(FileBody::Empty(busy));
    *response.status_mut() = code;
    // What Engine DJ's file server sends with every empty answer.
    let headers = response.headers_mut();
    headers.insert(
        "content-type",
        "text/html".parse().unwrap_or_else(|_| 0.into()),
    );
    headers.insert(
        "keep-alive",
        "timeout=5, max=5".parse().unwrap_or_else(|_| 0.into()),
    );
    response
}

/// `%3C%2FUsers%2F...%3E` to `/Users/...` (without the angle brackets).
pub fn decode_path(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    Some(text.strip_prefix('<')?.strip_suffix('>')?.to_string())
}

/// `bytes=from-` or `bytes=from-to` (one range), as (from, to inclusive).
fn parse_range(header: &str, size: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?;
    let (from, to) = spec.split_once('-')?;
    let from: u64 = from.parse().ok()?;
    let to = if to.is_empty() {
        size.checked_sub(1)?
    } else {
        to.parse().ok()?
    };
    (from <= to && from < size).then_some((from, to.min(size - 1)))
}

async fn handle<B: Backend>(
    backend: Arc<B>,
    trusted: Trusted,
    peer: std::net::IpAddr,
    request: Request<Incoming>,
    busy: Busy,
) -> Response<FileBody> {
    log::info!(
        "remote library: {} {} from {peer}",
        request.method(),
        request.uri().path().chars().take(80).collect::<String>()
    );
    if request.method() != Method::GET {
        return status(StatusCode::METHOD_NOT_ALLOWED, busy);
    }
    let path = request.uri().path();
    if path == "/ping" {
        return status(StatusCode::OK, busy);
    }
    let Some(encoded) = path.strip_prefix("/download/") else {
        return status(StatusCode::NOT_FOUND, busy);
    };
    if !trusted
        .lock()
        .map(|set| set.contains(&peer))
        .unwrap_or(false)
    {
        return status(StatusCode::FORBIDDEN, busy);
    }
    let Some(wanted) = decode_path(encoded) else {
        return status(StatusCode::BAD_REQUEST, busy);
    };
    let Some(real) = backend.file(&wanted).await else {
        return status(StatusCode::NOT_FOUND, busy);
    };
    let Ok(mut file) = File::open(&real).await else {
        return status(StatusCode::NOT_FOUND, busy);
    };
    let Ok(size) = file.metadata().await.map(|m| m.len()) else {
        return status(StatusCode::INTERNAL_SERVER_ERROR, busy);
    };
    let range = request
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| parse_range(v, size));
    let (from, len, code) = match range {
        Some((from, to)) => (from, to - from + 1, StatusCode::PARTIAL_CONTENT),
        None => (0, size, StatusCode::OK),
    };
    if from > 0 && file.seek(SeekFrom::Start(from)).await.is_err() {
        return status(StatusCode::INTERNAL_SERVER_ERROR, busy);
    }
    let mut response = Response::new(FileBody::File {
        file,
        left: len,
        buf: Box::new([0; 64 * 1024]),
        busy,
    });
    *response.status_mut() = code;
    let headers = response.headers_mut();
    headers.insert(
        "content-type",
        "application/octet-stream"
            .parse()
            .unwrap_or_else(|_| 0.into()),
    );
    headers.insert(
        "accept-ranges",
        "bytes".parse().unwrap_or_else(|_| 0.into()),
    );
    if code == StatusCode::PARTIAL_CONTENT
        && let Ok(v) = format!("bytes {from}-{}/{size}", from + len - 1).parse()
    {
        headers.insert("content-range", v);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_come_out_of_the_url() {
        let got =
            decode_path("%3C%2FUsers%2Fdennis%2FMusic%2FO%E2%80%99Flynn%2F1%20Luna%20Bay.aiff%3E");
        assert_eq!(
            got.as_deref(),
            Some("/Users/dennis/Music/O\u{2019}Flynn/1 Luna Bay.aiff")
        );
        assert_eq!(decode_path("%2Fno%2Fbrackets"), None);
        assert_eq!(decode_path("%3Cbad%ZZ%3E"), None);
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
    }
}
