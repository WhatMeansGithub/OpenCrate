//! The library service: gRPC over HTTP/2 without TLS (a player starts
//! speaking HTTP/2 at once, "prior knowledge"), one long connection per
//! player.

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hyper::body::Incoming;
use hyper::server::conn::http2;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use prost::Message;
use tokio::net::TcpListener;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinSet;

use crate::proto::*;
use crate::wire::{self, GrpcBody, Part};
use crate::{Backend, Player, Query, Trusted};

const TRUST: &str = "/networktrust.v1.NetworkTrustService/CreateTrust";
const LIBRARY: &str = "/enginelibrary.v1.EngineLibraryService/";

/// Tracks per answer message when the player doesn't say.
const CHUNK: usize = 25;

pub async fn run<B: Backend>(listener: TcpListener, backend: Arc<B>, trusted: Trusted) {
    // Dropping the set (when this task is stopped) ends every connection.
    let mut connections = JoinSet::new();
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            return;
        };
        let (backend, trusted) = (backend.clone(), trusted.clone());
        connections.spawn(async move {
            let session = Arc::new(Session {
                peer: peer.ip().to_canonical(),
                player: std::sync::Mutex::new(None),
                trusted: AtomicBool::new(false),
            });
            let service = service_fn(move |request| {
                let (backend, trusted, session) =
                    (backend.clone(), trusted.clone(), session.clone());
                async move { Ok::<_, Infallible>(call(backend, trusted, session, request).await) }
            });
            if let Err(e) = http2::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(stream), service)
                .await
            {
                log::debug!("remote library: connection from {peer} ended: {e}");
            }
        });
    }
}

/// One player's connection: who it is and whether it was trusted.
struct Session {
    peer: IpAddr,
    player: std::sync::Mutex<Option<String>>,
    trusted: AtomicBool,
}

async fn call<B: Backend>(
    backend: Arc<B>,
    trusted: Trusted,
    session: Arc<Session>,
    request: Request<Incoming>,
) -> Response<GrpcBody> {
    let path = request.uri().path().to_string();
    let messages = match wire::read_messages(request.into_body()).await {
        Ok(m) => m,
        Err(_) => return wire::unary(None, wire::INTERNAL, "the request broke off"),
    };
    let first = messages.first().cloned().unwrap_or_default();
    log::info!(
        "remote library: call {} from {}",
        path.rsplit('/').next().unwrap_or(&path),
        session.peer
    );

    if path == TRUST {
        let Ok(ask) = CreateTrustRequest::decode(first) else {
            return wire::unary(None, wire::INTERNAL, "bad request");
        };
        let player = Player {
            id: ask.client_id.clone(),
            name: ask.name,
            address: session.peer,
        };
        return if backend.trust(&player).await {
            session.trusted.store(true, Ordering::SeqCst);
            *session.player.lock().unwrap_or_else(|e| e.into_inner()) = Some(ask.client_id);
            if let Ok(mut set) = trusted.lock() {
                set.insert(session.peer);
            }
            wire::unary(
                Some(wire::frame(&CreateTrustResponse { ok: Some(Empty {}) })),
                wire::OK,
                "",
            )
        } else {
            wire::unary(None, wire::PERMISSION_DENIED, "not allowed")
        };
    }
    let Some(method) = path.strip_prefix(LIBRARY) else {
        return wire::unary(None, wire::UNIMPLEMENTED, "unknown service");
    };
    if !session.trusted.load(Ordering::SeqCst) {
        return wire::unary(None, wire::UNAUTHENTICATED, "not trusted");
    }
    match method {
        "GetLibrary" => {
            let playlists = backend.playlists().await;
            wire::unary(
                Some(wire::frame(&LibraryResponse { playlists })),
                wire::OK,
                "",
            )
        }
        "GetTracks" => {
            let Ok(ask) = TracksRequest::decode(first) else {
                return wire::unary(None, wire::INTERNAL, "bad request");
            };
            let query = if ask.playlist.is_empty() {
                Query::All
            } else {
                Query::Playlist(ask.playlist)
            };
            stream_tracks(backend, query, ask.sort, ask.chunk)
        }
        "SearchTracks" => {
            let Ok(ask) = SearchRequest::decode(first) else {
                return wire::unary(None, wire::INTERNAL, "bad request");
            };
            stream_tracks(backend, Query::Search(ask.text), ask.sort, ask.chunk)
        }
        "GetSearchFilters" => {
            let Ok(ask) = SearchFiltersRequest::decode(first) else {
                return wire::unary(None, wire::INTERNAL, "bad request");
            };
            let filters = backend.filters(&ask.text).await;
            let answer = SearchFiltersResponse {
                filters: Some(filters),
            };
            wire::unary(Some(wire::frame(&answer)), wire::OK, "")
        }
        "GetTrack" => {
            let Ok(ask) = TrackRequest::decode(first) else {
                return wire::unary(None, wire::INTERNAL, "bad request");
            };
            match backend.track(&ask.id).await {
                Some(track) => wire::unary(Some(wire::frame(&track)), wire::OK, ""),
                None => wire::unary(None, wire::NOT_FOUND, "no such track"),
            }
        }
        "PutEvents" => {
            if let Ok(ask) = PutEventsRequest::decode(first)
                && let Some(events) = ask.from
            {
                let player = session
                    .player
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                backend
                    .put_events(player.as_deref().unwrap_or(""), events)
                    .await;
            }
            wire::unary(Some(wire::frame(&Empty {})), wire::OK, "")
        }
        "EventStream" => event_stream(backend),
        _ => wire::unary(None, wire::UNIMPLEMENTED, "unknown method"),
    }
}

/// Answer a track list in messages of `chunk` tracks, loading each only when
/// the player has taken the one before: a player asks for the whole
/// collection and cancels once it has enough.
fn stream_tracks<B: Backend>(
    backend: Arc<B>,
    query: Query,
    sort: Option<Sort>,
    chunk: i32,
) -> Response<GrpcBody> {
    let size = if chunk > 0 { chunk as usize } else { CHUNK };
    let (tx, body) = GrpcBody::channel(1);
    tokio::spawn(async move {
        let ids = backend.track_ids(&query, sort.as_ref()).await;
        for part in ids.chunks(size) {
            let tracks = backend.tracks(part.to_vec()).await;
            // A closed channel: the player cancelled.
            if tx
                .send(Part::Message(wire::frame(&TracksResponse { tracks })))
                .await
                .is_err()
            {
                return;
            }
        }
        let _ = tx.send(Part::Status(wire::OK, String::new())).await;
    });
    wire::response(body)
}

/// Tell the player what changes on the computer, until it goes away.
fn event_stream<B: Backend>(backend: Arc<B>) -> Response<GrpcBody> {
    let (tx, body) = GrpcBody::channel(8);
    let mut changes = backend.subscribe();
    tokio::spawn(async move {
        // What Engine DJ opens the stream with: the library and the
        // playlists "changed" (the player reads them).
        let hello = EventsMessage {
            events: vec![
                Event {
                    library_changed: Some(Empty {}),
                    ..Event::default()
                },
                Event {
                    playlist_changed: Some(PlaylistChanged::default()),
                    ..Event::default()
                },
            ],
        };
        if tx.send(Part::Message(wire::frame(&hello))).await.is_err() {
            return;
        }
        loop {
            let message = match changes.recv().await {
                Ok(message) => message,
                // Missed some: have the player read everything again.
                Err(RecvError::Lagged(_)) => EventsMessage {
                    events: vec![Event {
                        library_changed: Some(Empty {}),
                        ..Event::default()
                    }],
                },
                Err(RecvError::Closed) => return,
            };
            if tx.send(Part::Message(wire::frame(&message))).await.is_err() {
                return;
            }
        }
    });
    wire::response(body)
}
