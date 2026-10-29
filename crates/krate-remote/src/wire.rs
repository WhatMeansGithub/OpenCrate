//! gRPC on the wire: messages are a protobuf preceded by 5 bytes (a
//! "compressed" flag and the length), sent as the body of an HTTP/2 request
//! or response; the answer ends with `grpc-status` in the trailers.

use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::{BufMut, Bytes, BytesMut};
use http_body_util::BodyExt;
use hyper::HeaderMap;
use hyper::body::{Body, Frame};
use prost::Message;
use tokio::sync::mpsc;

/// gRPC status codes this server uses.
pub const OK: u32 = 0;
pub const UNIMPLEMENTED: u32 = 12;
pub const INTERNAL: u32 = 13;
pub const UNAUTHENTICATED: u32 = 16;
pub const PERMISSION_DENIED: u32 = 7;
pub const NOT_FOUND: u32 = 5;

/// One message with its 5-byte header.
pub fn frame(message: &impl Message) -> Bytes {
    let body = message.encode_to_vec();
    let mut out = BytesMut::with_capacity(5 + body.len());
    out.put_u8(0); // not compressed
    out.put_u32(body.len() as u32);
    out.extend_from_slice(&body);
    out.freeze()
}

/// The messages in a request body (the players send one per call).
pub async fn read_messages(body: hyper::body::Incoming) -> Result<Vec<Bytes>, hyper::Error> {
    let all = body.collect().await?.to_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at + 5 <= all.len() {
        let len = u32::from_be_bytes([all[at + 1], all[at + 2], all[at + 3], all[at + 4]]) as usize;
        let end = (at + 5 + len).min(all.len());
        out.push(all.slice(at + 5..end));
        at = end;
    }
    Ok(out)
}

/// What goes into a response body: a message, then how the call ended.
pub enum Part {
    Message(Bytes),
    Status(u32, String),
}

/// A response body fed through a channel. `Body` is hyper's trait for
/// "something that produces frames when polled"; polling the receiver means
/// a slow player (HTTP/2 flow control) slows the producer down instead of
/// the server holding everything in memory, and when the player cancels the
/// call hyper drops the body, which the sender notices as a closed channel.
pub struct GrpcBody {
    rx: mpsc::Receiver<Part>,
    done: bool,
}

impl GrpcBody {
    /// A body and the sender that fills it. `room` is how many messages may
    /// wait for the player.
    pub fn channel(room: usize) -> (mpsc::Sender<Part>, GrpcBody) {
        let (tx, rx) = mpsc::channel(room);
        (tx, GrpcBody { rx, done: false })
    }
}

impl Body for GrpcBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        if self.done {
            return Poll::Ready(None);
        }
        match self.rx.poll_recv(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Part::Message(bytes))) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
            Poll::Ready(Some(Part::Status(code, text))) => {
                self.done = true;
                Poll::Ready(Some(Ok(Frame::trailers(trailers(code, &text)))))
            }
            // The producer ended without saying how: that is a normal end.
            Poll::Ready(None) => {
                self.done = true;
                Poll::Ready(Some(Ok(Frame::trailers(trailers(OK, "")))))
            }
        }
    }
}

fn trailers(code: u32, text: &str) -> HeaderMap {
    let mut map = HeaderMap::new();
    map.insert(
        "grpc-status",
        code.to_string().parse().unwrap_or_else(|_| 2.into()),
    );
    if !text.is_empty()
        && let Ok(value) = text.replace(['\n', '\r'], " ").parse()
    {
        map.insert("grpc-message", value);
    }
    map
}

/// The response for a call: `200` with the gRPC content type; the body
/// carries the messages and the status.
pub fn response(body: GrpcBody) -> hyper::Response<GrpcBody> {
    let mut response = hyper::Response::new(body);
    response.headers_mut().insert(
        "content-type",
        "application/grpc".parse().unwrap_or_else(|_| 0.into()),
    );
    response
}

/// An answer of one message (or none) and a status.
pub fn unary(message: Option<Bytes>, code: u32, text: &str) -> hyper::Response<GrpcBody> {
    let (tx, body) = GrpcBody::channel(3);
    if let Some(m) = message {
        let _ = tx.try_send(Part::Message(m));
    }
    let _ = tx.try_send(Part::Status(code, text.to_string()));
    response(body)
}
