//! OpenCrate's remote library: what Engine DJ's "Engine Remote Library"
//! does, so Denon / Engine OS players on the same network can browse and play
//! the library of the computer OpenCrate runs on. The protocol was written
//! down from Wireshark captures of an SC6000 and Engine DJ (see
//! docs/design/engine-remote-library.md): UDP discovery, gRPC over plain
//! HTTP/2 and an HTTP/1.1 file server.
//!
//! This crate is only the network side. What the library holds, who is
//! trusted and what happens to a cue the player edits is decided by the
//! [`Backend`] it is given.

use std::collections::HashSet;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

mod discovery;
mod files;
mod grpc;
pub mod proto;
mod wire;

/// Where Engine DJ listens (the players only try these).
pub const DISCOVERY_PORT: u16 = 11224;
pub const GRPC_PORT: u16 = 50010;
pub const FILES_PORT: u16 = 50020;

/// What a player asks for in a track list.
#[derive(Debug, Clone, PartialEq)]
pub enum Query {
    /// Every track, sorted by `Sort`.
    All,
    /// The tracks of a playlist (its id as in `playlists`).
    Playlist(String),
    /// Tracks matching text.
    Search(String),
}

/// A player asking to be trusted.
#[derive(Debug, Clone)]
pub struct Player {
    pub id: String,
    pub name: String,
    pub address: IpAddr,
}

/// What the remote library shows and does. `impl Future` in the signatures
/// means "an async function": the server awaits them.
pub trait Backend: Send + Sync + 'static {
    /// The computer's name, as the players list it.
    fn computer_name(&self) -> String;
    /// A fixed 16-byte id of this installation (the discovery answer's id).
    fn instance_id(&self) -> [u8; 16];
    /// Shown next to the name ("OpenCrate 0.1.23").
    fn version(&self) -> String;
    /// Whether `player` may use the library: waits for the person at the
    /// computer to answer.
    fn trust(&self, player: &Player) -> impl Future<Output = bool> + Send;
    /// The playlist tree.
    fn playlists(&self) -> impl Future<Output = Vec<proto::Playlist>> + Send;
    /// The ids of the tracks for a query, in order.
    fn track_ids(
        &self,
        query: &Query,
        sort: Option<&proto::Sort>,
    ) -> impl Future<Output = Vec<String>> + Send;
    /// The entries (with artwork) for track ids, in the same order.
    fn tracks(&self, ids: Vec<String>)
    -> impl Future<Output = Vec<proto::TrackWithArtwork>> + Send;
    /// What narrows a search down.
    fn filters(&self, text: &str) -> impl Future<Output = proto::Filters> + Send;
    /// One track with its file and analysis.
    fn track(&self, id: &str) -> impl Future<Output = Option<proto::TrackResponse>> + Send;
    /// The file for a path a player downloads, only if it belongs to the
    /// library (never any other path).
    fn file(&self, path: &str) -> impl Future<Output = Option<PathBuf>> + Send;
    /// What the player changed (a cue, a loop).
    fn put_events(
        &self,
        player: &str,
        events: proto::PlayerEvents,
    ) -> impl Future<Output = ()> + Send;
    /// Changes on the computer to push to the players.
    fn subscribe(&self) -> broadcast::Receiver<proto::EventsMessage>;
}

/// Ports to listen on; `0` picks a free one (tests).
#[derive(Debug, Clone, Copy)]
pub struct Ports {
    pub discovery: u16,
    pub grpc: u16,
    pub files: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Ports {
            discovery: DISCOVERY_PORT,
            grpc: GRPC_PORT,
            files: FILES_PORT,
        }
    }
}

/// Players (by address) that were trusted this session: they may download.
pub(crate) type Trusted = Arc<Mutex<HashSet<IpAddr>>>;

/// A running remote library; dropping it (or `stop`) ends everything.
pub struct Running {
    pub discovery: SocketAddr,
    pub grpc: SocketAddr,
    pub files: SocketAddr,
    tasks: Vec<JoinHandle<()>>,
}

impl Running {
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Listen on a port on IPv6 too when the system lets a socket take both
/// (Engine DJ's servers are reachable either way); plain IPv4 otherwise.
async fn listen(port: u16) -> std::io::Result<TcpListener> {
    match TcpListener::bind(("::", port)).await {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind(("0.0.0.0", port)).await,
    }
}

/// Start listening. Fails if a port is taken (Engine DJ open, most likely).
pub async fn start<B: Backend>(backend: Arc<B>, ports: Ports) -> std::io::Result<Running> {
    let grpc_listener = listen(ports.grpc).await?;
    let files_listener = listen(ports.files).await?;
    let udp = UdpSocket::bind(("0.0.0.0", ports.discovery)).await?;
    let grpc_addr = grpc_listener.local_addr()?;
    let files_addr = files_listener.local_addr()?;
    let discovery_addr = udp.local_addr()?;
    let trusted: Trusted = Arc::default();
    log::info!(
        "remote library: discovery on {discovery_addr}, library on {grpc_addr}, files on {files_addr}"
    );
    let tasks = vec![
        tokio::spawn(discovery::run(udp, backend.clone(), grpc_addr.port())),
        tokio::spawn(grpc::run(grpc_listener, backend.clone(), trusted.clone())),
        tokio::spawn(files::run(files_listener, backend, trusted)),
    ];
    Ok(Running {
        discovery: discovery_addr,
        grpc: grpc_addr,
        files: files_addr,
        tasks,
    })
}
