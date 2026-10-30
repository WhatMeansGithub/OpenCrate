//! A pretend player (a gRPC client speaking what the SC6000 spoke in the
//! captures) against the server with a small fake library.

use std::path::PathBuf;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::{TokioExecutor, TokioIo};
use krate_remote::proto::*;
use krate_remote::{Backend, Player, Ports, Query};
use prost::Message;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::broadcast;

struct Fake {
    trust: bool,
    file: PathBuf,
    events: broadcast::Sender<EventsMessage>,
    put: std::sync::Mutex<Vec<(String, PlayerEvents)>>,
}

fn track(n: usize) -> Track {
    Track {
        id: format!("{n} lib"),
        title: format!("Title {n}"),
        ..Track::default()
    }
}

impl Backend for Fake {
    fn computer_name(&self) -> String {
        "Test computer".into()
    }
    fn instance_id(&self) -> [u8; 16] {
        [7; 16]
    }
    fn version(&self) -> String {
        "OpenCrate test".into()
    }
    async fn trust(&self, _: &Player) -> bool {
        self.trust
    }
    async fn playlists(&self) -> Vec<Playlist> {
        vec![Playlist {
            id: "1".into(),
            name: "Mix".into(),
            saved: 1,
            ..Playlist::default()
        }]
    }
    async fn track_ids(&self, query: &Query, _: Option<&Sort>) -> Vec<String> {
        match query {
            Query::All => (1..=60).map(|n| format!("{n} lib")).collect(),
            Query::Playlist(id) if id == "1" => (1..=3).map(|n| format!("{n} lib")).collect(),
            _ => Vec::new(),
        }
    }
    async fn tracks(&self, ids: Vec<String>) -> Vec<TrackWithArtwork> {
        ids.iter()
            .map(|id| {
                let n = id.split(' ').next().unwrap().parse().unwrap();
                TrackWithArtwork {
                    track: Some(track(n)),
                    artwork: vec![0x89, b'P'],
                }
            })
            .collect()
    }
    async fn filters(&self, _: &str) -> Filters {
        Filters::default()
    }
    async fn track(&self, id: &str) -> Option<TrackResponse> {
        (id == "1 lib").then(|| TrackResponse {
            files: Some(Files {
                files: vec![FileRef {
                    path: format!("<{}>", self.file.display()),
                    size: 10,
                }],
            }),
            track: Some(track(1)),
            ..TrackResponse::default()
        })
    }
    async fn file(&self, path: &str) -> Option<PathBuf> {
        (path == self.file.to_string_lossy()).then(|| self.file.clone())
    }
    async fn put_events(&self, player: &str, events: PlayerEvents) {
        self.put.lock().unwrap().push((player.to_string(), events));
    }
    fn subscribe(&self) -> broadcast::Receiver<EventsMessage> {
        self.events.subscribe()
    }
}

type Client = hyper::client::conn::http2::SendRequest<Full<Bytes>>;

async fn connect(addr: std::net::SocketAddr) -> Client {
    let stream = TcpStream::connect(addr).await.unwrap();
    let (sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    sender
}

fn framed(message: &impl Message) -> Bytes {
    let body = message.encode_to_vec();
    let mut out = vec![0u8];
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    Bytes::from(out)
}

/// The messages of a response and its `grpc-status`.
async fn call(client: &mut Client, path: &str, message: impl Message) -> (Vec<Bytes>, Option<u32>) {
    let request = Request::post(format!("http://player{path}"))
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .body(Full::new(framed(&message)))
        .unwrap();
    let response = client.send_request(request).await.unwrap();
    let collected = response.into_body().collect().await.unwrap();
    let status = collected
        .trailers()
        .and_then(|t| t.get("grpc-status"))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let all = collected.to_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at + 5 <= all.len() {
        let len = u32::from_be_bytes([all[at + 1], all[at + 2], all[at + 3], all[at + 4]]) as usize;
        out.push(all.slice(at + 5..at + 5 + len));
        at += 5 + len;
    }
    (out, status)
}

const TRUST: &str = "/networktrust.v1.NetworkTrustService/CreateTrust";
const LIB: &str = "/enginelibrary.v1.EngineLibraryService/";

async fn start(trust: bool) -> (krate_remote::Running, Arc<Fake>, tempfile_guard::Guard) {
    let dir = tempfile_guard::Guard::new();
    let file = dir.path().join("song.aiff");
    std::fs::write(&file, b"0123456789").unwrap();
    let backend = Arc::new(Fake {
        trust,
        file,
        events: broadcast::channel(16).0,
        put: Default::default(),
    });
    let ports = Ports {
        discovery: 0,
        grpc: 0,
        files: 0,
    };
    let running = krate_remote::start(backend.clone(), ports).await.unwrap();
    (running, backend, dir)
}

/// A scratch folder that goes away (the test crate has no tempfile).
mod tempfile_guard {
    use std::path::{Path, PathBuf};
    pub struct Guard(PathBuf);
    impl Guard {
        pub fn new() -> Self {
            // A counter as well as the time: tests start within the same
            // microsecond and must not share a folder.
            static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let p = std::env::temp_dir().join(format!(
                "krate-remote-test-{}-{n}-{}",
                std::process::id(),
                rand_part()
            ));
            std::fs::create_dir_all(&p).unwrap();
            Guard(p)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn rand_part() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }
}

#[tokio::test]
async fn a_player_is_refused_until_it_is_trusted() {
    let (running, _, _dir) = start(false).await;
    let mut player = connect(running.grpc).await;
    let (_, status) = call(&mut player, &format!("{LIB}GetLibrary"), Empty {}).await;
    assert_eq!(status, Some(16), "not trusted yet");
    let ask = CreateTrustRequest {
        client_id: "p1".into(),
        name: "SC6000".into(),
    };
    let (_, status) = call(&mut player, TRUST, ask).await;
    assert_eq!(status, Some(7), "the person said no");
}

#[tokio::test]
async fn browsing_a_trusted_players_library() {
    let (running, backend, dir) = start(true).await;
    let mut player = connect(running.grpc).await;
    let ask = CreateTrustRequest {
        client_id: "p1".into(),
        name: "SC6000".into(),
    };
    let (answer, status) = call(&mut player, TRUST, ask).await;
    assert_eq!(status, Some(0));
    assert_eq!(answer.len(), 1);

    // The playlist tree.
    let (answer, _) = call(&mut player, &format!("{LIB}GetLibrary"), Empty {}).await;
    let tree = LibraryResponse::decode(answer[0].clone()).unwrap();
    assert_eq!(tree.playlists[0].name, "Mix");

    // The whole collection comes in messages of 25.
    let ask = TracksRequest {
        chunk: 25,
        ..TracksRequest::default()
    };
    let (answer, status) = call(&mut player, &format!("{LIB}GetTracks"), ask).await;
    assert_eq!(status, Some(0));
    let sizes: Vec<usize> = answer
        .iter()
        .map(|m| TracksResponse::decode(m.clone()).unwrap().tracks.len())
        .collect();
    assert_eq!(sizes, [25, 25, 10]);

    // A playlist.
    let ask = TracksRequest {
        playlist: "1".into(),
        chunk: 25,
        ..TracksRequest::default()
    };
    let (answer, _) = call(&mut player, &format!("{LIB}GetTracks"), ask).await;
    let got = TracksResponse::decode(answer[0].clone()).unwrap();
    assert_eq!(got.tracks.len(), 3);
    assert_eq!(got.tracks[1].track.as_ref().unwrap().title, "Title 2");

    // One track, and its file over HTTP.
    let (answer, _) = call(
        &mut player,
        &format!("{LIB}GetTrack"),
        TrackRequest { id: "1 lib".into() },
    )
    .await;
    let track = TrackResponse::decode(answer[0].clone()).unwrap();
    let path = track.files.unwrap().files[0].path.clone();
    let encoded: String = path
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let url = format!("http://{}/download/{encoded}", running.files);
    let body = http_get(&url).await;
    assert_eq!(body, b"0123456789");
    // A path outside the library is refused.
    let other = dir.path().join("other.txt");
    std::fs::write(&other, b"secret").unwrap();
    let encoded: String = format!("<{}>", other.display())
        .bytes()
        .map(|b| format!("%{b:02X}"))
        .collect();
    let (status, _) = http_status(&format!("http://{}/download/{encoded}", running.files)).await;
    assert_eq!(status, 404);

    // The player's cue edit reaches the backend.
    let put = PutEventsRequest {
        from: Some(PlayerEvents {
            client_id: "p1".into(),
            ..PlayerEvents::default()
        }),
    };
    let (_, status) = call(&mut player, &format!("{LIB}PutEvents"), put).await;
    assert_eq!(status, Some(0));
    assert_eq!(backend.put.lock().unwrap()[0].0, "p1");
}

#[tokio::test]
async fn files_need_a_trusted_player() {
    let (running, _, _dir) = start(true).await;
    // /ping is open (the player pings before it asks for trust).
    let (status, _) = http_status(&format!("http://{}/ping", running.files)).await;
    assert_eq!(status, 200);
    let (status, _) = http_status(&format!("http://{}/download/%3C%2Fx%3E", running.files)).await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn the_event_stream_starts_and_carries_changes() {
    let (running, backend, _dir) = start(true).await;
    let mut player = connect(running.grpc).await;
    let ask = CreateTrustRequest {
        client_id: "p1".into(),
        name: "SC6000".into(),
    };
    call(&mut player, TRUST, ask).await;
    let request = Request::post(format!("http://player{LIB}EventStream"))
        .header("content-type", "application/grpc")
        .body(Full::new(framed(&EventStreamRequest {
            client_id: "p1".into(),
        })))
        .unwrap();
    let response = player.send_request(request).await.unwrap();
    let mut body = response.into_body();
    let first = next_message(&mut body).await;
    let hello = EventsMessage::decode(first).unwrap();
    assert!(hello.events[0].library_changed.is_some());
    backend
        .events
        .send(EventsMessage {
            events: vec![Event {
                playlist_changed: Some(PlaylistChanged {
                    ids: vec!["1".into()],
                }),
                ..Event::default()
            }],
        })
        .unwrap();
    let pushed = EventsMessage::decode(next_message(&mut body).await).unwrap();
    assert_eq!(
        pushed.events[0].playlist_changed.as_ref().unwrap().ids,
        ["1"]
    );
}

#[tokio::test]
async fn discovery_is_answered() {
    let (running, _, _dir) = start(true).await;
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket
        .send_to(b"EAAS\x01\x00", ("127.0.0.1", running.discovery.port()))
        .await
        .unwrap();
    let mut buf = [0u8; 512];
    let (n, _) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        socket.recv_from(&mut buf),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(&buf[..6], b"EAAS\x01\x01");
    let text = String::from_utf8_lossy(&buf[..n]);
    assert!(text.contains(&format!("grpc://127.0.0.1:{}", running.grpc.port())));
}

async fn next_message(body: &mut hyper::body::Incoming) -> Bytes {
    loop {
        let frame = body.frame().await.expect("the stream ended").unwrap();
        if let Ok(data) = frame.into_data() {
            return data.slice(5..);
        }
    }
}

async fn http_get(url: &str) -> Vec<u8> {
    let (code, body) = http_status(url).await;
    assert_eq!(code, 200, "GET {url}");
    body
}

/// A bare HTTP/1.1 GET over a TCP socket (no client library needed).
async fn http_status(url: &str) -> (u16, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).await.unwrap();
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut all = Vec::new();
    stream.read_to_end(&mut all).await.unwrap();
    let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&all[..split]).to_string();
    let code = head.split(' ').nth(1).unwrap().parse().unwrap();
    (code, all[split + 4..].to_vec())
}

#[tokio::test]
async fn an_idle_file_connection_is_closed_after_five_seconds() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (running, _, _dir) = start(true).await;
    let mut stream = TcpStream::connect(running.files).await.unwrap();
    stream
        .write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut buf = [0u8; 512];
    let n = stream.read(&mut buf).await.unwrap();
    let head = String::from_utf8_lossy(&buf[..n]).to_string();
    assert!(head.contains("200 OK"), "{head}");
    assert!(head.contains("Content-Type: text/html"), "{head}");
    // Nothing more is asked: the server hangs up by itself.
    let ended = tokio::time::timeout(std::time::Duration::from_secs(9), stream.read(&mut buf))
        .await
        .expect("the server kept the idle connection open");
    assert_eq!(ended.unwrap(), 0);
}
